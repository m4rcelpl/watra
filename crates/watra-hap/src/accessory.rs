//! What Apple Home sees: one accessory with one switch.

use alloc::{string::String, vec, vec::Vec};
use watra_json::{Json, map};

use crate::Device;

const AID: u32 = 1;
const IDENTIFY: u32 = 2;
const ON: u32 = 11;

const NOT_WRITABLE: i32 = -70404;
const NOT_READABLE: i32 = -70405;
const NO_EVENTS: i32 = -70406;
const UNKNOWN: i32 = -70409;
const INVALID: i32 = -70410;
const FAILED: i32 = -70402;
/// Parts of one request. There are fewer characteristics than that, and the answer about each one is many times
/// longer than the question.
const MAX_PARTS: usize = 16;

struct Characteristic {
    iid: u32,
    /// Short form of the UUID that Apple gave it.
    kind: &'static str,
    format: &'static str,
    perms: &'static [&'static str],
}

const fn text(iid: u32, kind: &'static str) -> Characteristic {
    Characteristic { iid, kind, format: "string", perms: &["pr"] }
}

/// The numbers must never change, because Apple Home remembers them.
const SERVICES: [(u32, &str, &[Characteristic]); 3] = [
    (
        1,
        "3E",
        &[
            Characteristic { iid: IDENTIFY, kind: "14", format: "bool", perms: &["pw"] },
            text(3, "20"),
            text(4, "21"),
            text(5, "23"),
            text(6, "30"),
            text(7, "52"),
        ],
    ),
    (8, "A2", &[text(9, "37")]),
    (
        10,
        "49",
        &[
            // The last one tells the phone to announce every write, see `Server::trusted`.
            Characteristic { iid: ON, kind: "25", format: "bool", perms: &["pr", "pw", "ev", "tw"] },
            text(12, "23"),
        ],
    ),
];

fn find(aid: Option<u32>, iid: Option<u32>) -> Option<&'static Characteristic> {
    let mut all = SERVICES.iter().flat_map(|s| s.2);
    all.find(|c| aid == Some(AID) && iid == Some(c.iid))
}

/// None if it cannot be read.
fn read(iid: u32, id: &str, device: &mut impl Device) -> Option<Json> {
    Some(match iid {
        3 => "Watra".into(),
        4 => device.model().into(),
        5 | 12 => device.name().into(),
        6 => id.into(),
        7 => device.firmware().into(),
        9 => "1.1.0".into(),
        ON => device.is_on().into(),
        _ => return None,
    })
}

fn describe(c: &Characteristic) -> Vec<(String, Json)> {
    let perms: Vec<Json> = c.perms.iter().map(|p| (*p).into()).collect();
    vec![("type".into(), c.kind.into()), ("perms".into(), Json::List(perms)), ("format".into(), c.format.into())]
}

/// `GET /accessories`. `id` is the serial number.
pub fn all(id: &str, device: &mut impl Device) -> Json {
    let mut services = Vec::new();
    for (iid, kind, characteristics) in &SERVICES {
        let mut list = Vec::new();
        for c in *characteristics {
            let mut item = describe(c);
            item.push(("iid".into(), c.iid.into()));
            if let Some(value) = read(c.iid, id, device) {
                item.push(("value".into(), value));
            }
            list.push(Json::Map(item));
        }
        services.push(map! { "iid": *iid, "type": *kind, "characteristics": Json::List(list) });
    }
    map! { "accessories": Json::List(vec![map! { "aid": AID, "services": Json::List(services) }]) }
}

/// `GET /characteristics?id=1.11`. Returns whether all of them could be read, and the answer.
pub fn get(query: &str, id: &str, events: bool, device: &mut impl Device) -> Option<(bool, Json)> {
    let option = |name: &str| query.split('&').find_map(|q| q.strip_prefix(name)?.strip_prefix('='));
    let wanted = option("id")?;
    if wanted.split(',').count() > MAX_PARTS {
        return None;
    }
    let mut found = Vec::new();
    for one in wanted.split(',') {
        let (aid, iid) = one.split_once('.')?;
        let (aid, iid): (u32, u32) = (aid.parse().ok()?, iid.parse().ok()?);
        let c = find(Some(aid), Some(iid));
        let value = c.and_then(|c| read(c.iid, id, device));
        let result = match (c, value) {
            (_, Some(value)) => Ok(value),
            (Some(_), None) => Err(NOT_READABLE),
            (None, None) => Err(UNKNOWN),
        };
        found.push((aid, iid, c, result));
    }
    let good = found.iter().all(|f| f.3.is_ok());
    let list = found.into_iter().map(|(aid, iid, c, result)| {
        let mut item = vec![("aid".into(), aid.into()), ("iid".into(), iid.into())];
        match result {
            Ok(value) => item.push(("value".into(), value)),
            Err(status) => item.push(("status".into(), status.into())),
        }
        if !good && !item.iter().any(|(k, _)| k == "status") {
            item.push(("status".into(), 0.into()));
        }
        for (key, value) in c.map(describe).unwrap_or_default() {
            let wanted = match &key[..] {
                "format" => "meta",
                k => k,
            };
            if option(wanted) == Some("1") {
                item.push((key, value));
            }
        }
        if option("ev") == Some("1") {
            item.push(("ev".into(), (events && iid == ON).into()));
        }
        Json::Map(item)
    });
    Some((good, map! { "characteristics": Json::List(list.collect()) }))
}

/// What one connection wants to hear about.
#[derive(Default)]
pub struct Events {
    pub wanted: bool,
    /// The last state that the phone knows.
    pub seen: bool,
}

/// Whether a write has no more parts than a phone could need.
pub fn is_short(body: &Json) -> bool {
    body.get("characteristics").list().len() <= MAX_PARTS
}

/// `PUT /characteristics`. Returns None when everything worked, or else what happened to each part.
/// `in_time` is None for a write that nobody announced. After a late one the phone does not want it any
/// more.
pub fn put(body: &Json, in_time: Option<bool>, events: &mut Events, device: &mut impl Device) -> Option<Json> {
    let mut results = Vec::new();
    for item in body.get("characteristics").list() {
        let (aid, iid) = (item.get("aid").int::<u32>(), item.get("iid").int::<u32>());
        let status = match in_time {
            Some(false) => Err(INVALID),
            _ => write(find(aid, iid), item, in_time.is_some(), events, device),
        };
        results.push((aid, iid, status.err().unwrap_or(0)));
    }
    if results.iter().all(|r| r.2 == 0) {
        return None;
    }
    let list = results.into_iter().map(|(aid, iid, status)| map! { "aid": aid, "iid": iid, "status": status });
    Some(map! { "characteristics": Json::List(list.collect()) })
}

fn write(
    c: Option<&Characteristic>,
    item: &Json,
    timed: bool,
    events: &mut Events,
    device: &mut impl Device,
) -> Result<(), i32> {
    let iid = c.ok_or(UNKNOWN)?.iid;
    match item.get("ev") {
        Json::Null => (),
        Json::Bool(_) if iid != ON => return Err(NO_EVENTS),
        Json::Bool(on) => *events = Events { wanted: *on, seen: device.is_on() },
        _ => return Err(INVALID),
    }
    let on = match item.get("value") {
        Json::Null => return Ok(()),
        Json::Bool(on) => *on,
        // Both are right for Apple.
        n => match n.int::<u8>() {
            Some(n @ 0..=1) => n == 1,
            _ => return Err(INVALID),
        },
    };
    match iid {
        IDENTIFY => device.identify(),
        // Nobody knows how old it is.
        ON if !timed => return Err(INVALID),
        ON => {
            if !device.switch(on) {
                return Err(FAILED);
            }
            // The phone that switched knows about it already.
            events.seen = on;
        }
        _ => return Err(NOT_WRITABLE),
    }
    Ok(())
}

pub fn changed(on: bool) -> Json {
    map! { "characteristics": Json::List(vec![map! { "aid": AID, "iid": ON, "value": on }]) }
}
