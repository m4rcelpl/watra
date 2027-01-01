//! Brings a release to a device, and decides whether it stays there.
//!
//! The device checks the signature by itself. The hub only carries the file, so it has no key, and
//! whoever takes it over cannot make firmware of their own.

use crate::core::Hub;
use std::{
    fs,
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use watra_proto::{
    codec::Reader,
    crypto::Rejected,
    msg::{
        NetState, Op, TunnelState,
        update::{self, HEAD, PIECE, Refusal, Report},
    },
};

/// How long a transfer may stand still, until the hub gives up.
const PATIENCE: Duration = Duration::from_secs(10 * 60);
/// And how long it may take. Somebody in the network who lets through only a little must not keep it open.
const LONGEST: Duration = Duration::from_secs(60 * 60);
/// The device takes the old firmware back after 10 minutes, and then needs a moment to say so.
const TRIAL: Duration = Duration::from_secs(12 * 60);
/// The device restarts a moment after its last answer. Until then the old firmware still talks.
const RESTART: Duration = Duration::from_secs(3);

/// The releases in this directory, as tools/release.sh names them: the model and the number.
fn releases(dir: &Path) -> Vec<(String, u32)> {
    let name = |e: fs::DirEntry| e.file_name().into_string().ok();
    let parse = |name: String| {
        let (model, number) = name.strip_suffix(".watra")?.rsplit_once('-')?;
        Some((model.to_string(), number.parse().ok()?))
    };
    let mut found: Vec<_> =
        fs::read_dir(dir).into_iter().flatten().flatten().filter_map(name).filter_map(parse).collect();
    found.sort();
    found
}

/// Tells the hub about new files.
pub fn watch(hub: &Hub, dir: &Path) {
    loop {
        hub.set_releases(releases(dir));
        thread::sleep(Duration::from_secs(5));
    }
}

/// Starts to bring a release to a device. How it goes is part of the state of the hub. The number is
/// the one that somebody agreed to: a newer file may have come since.
pub fn start(hub: &Arc<Hub>, dir: &Path, id: &str, number: u32) -> Result<(), String> {
    let (model, _) = hub.offer(id)?;
    let file = fs::read(dir.join(format!("{model}-{number}.watra"))).map_err(|_| "no_release")?;
    // The device checks the signature. But it would wait for the rest of half a file.
    let word = |at: usize| Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?));
    if word(24) != Some(number) || word(28).map(|size| size as usize + HEAD) != Some(file.len()) {
        return Err("not_signed".into());
    }
    hub.start_job(id, number, file.len().saturating_sub(HEAD))?;
    let (hub, id) = (hub.clone(), id.to_string());
    thread::spawn(move || {
        let result = bring(&hub, &id, number, &file);
        println!("[update] {id} to {number}: {result:?}");
        hub.end_job(&id, result);
    });
    Ok(())
}

/// Keeps the firmware that is on trial, because somebody says so.
pub fn keep(hub: &Hub, id: &str) -> Result<(), String> {
    let running = ask(hub, id, &[])?.running;
    refused(&ask(hub, id, &step(update::CONFIRM, running))?)
}

fn step(step: u8, number: u32) -> Vec<u8> {
    [&[step][..], &number.to_le_bytes()].concat()
}

fn ask(hub: &Hub, id: &str, args: &[u8]) -> Result<Report, String> {
    let answer = hub.request(id, Op::Update, args.to_vec())?;
    Report::read(&answer).map_err(|_| "failed".into())
}

fn refused(r: &Report) -> Result<(), String> {
    match r.refusal {
        0 => Ok(()),
        n => Err(update::NAMES.get(n as usize - 1).copied().unwrap_or("failed").into()),
    }
}

/// Whether Wi-Fi works, and the way from the internet.
fn ways(hub: &Hub, id: &str) -> Result<(bool, bool), String> {
    let answer = hub.request(id, Op::Net, Vec::new())?;
    let read = || {
        let mut r = Reader(&answer);
        let wifi = r.u8()?;
        // The address, the name of the network, why it failed, and whether there is a panel.
        r.take(4)?;
        r.bytes()?;
        r.bytes()?;
        r.u8()?;
        Ok((wifi == NetState::Online as u8, r.u8()? == TunnelState::Online as u8))
    };
    read().map_err(|_: Rejected| "failed".into())
}

/// The whole way: sends the file, waits for the restart, and confirms the new firmware when everything
/// works that worked before. If it does not, the device takes the old one back by itself.
pub fn bring(hub: &Hub, id: &str, number: u32, file: &[u8]) -> Result<(), String> {
    let before = ways(hub, id)?;
    send(hub, id, number, file)?;
    hub.job_checks(id);
    thread::sleep(RESTART);
    let start = Instant::now();
    while start.elapsed() < TRIAL {
        match ask(hub, id, &[]) {
            Ok(r) if r.running != number => return Err("went_back".into()),
            Ok(r) if r.left == 0 => return Ok(()),
            Ok(_) => {
                if ways(hub, id).is_ok_and(|now| now.0 >= before.0 && now.1 >= before.1) {
                    match ask(hub, id, &step(update::CONFIRM, number)) {
                        // The next round tells what became of it.
                        Ok(r) if r.refusal == 0 => continue,
                        Ok(r) if r.refusal != Refusal::Busy as u8 => return refused(&r),
                        _ => (),
                    }
                }
            }
            Err(_) => (),
        }
        thread::sleep(Duration::from_secs(1));
    }
    Err("lost".into())
}

/// Ends when the device has all of it and restarts.
pub fn send(hub: &Hub, id: &str, number: u32, file: &[u8]) -> Result<(), String> {
    let (head, image) = file.split_at_checked(HEAD).ok_or("not_signed")?;
    let begin = [&[update::BEGIN], head].concat();
    let mut args = begin.clone();
    let (mut most, mut moved, start) = (0, Instant::now(), Instant::now());
    // Before that the device may run this number already, and has to refuse the file.
    let mut accepted = false;
    while moved.elapsed() < PATIENCE && start.elapsed() < LONGEST {
        let pause = match ask(hub, id, &args) {
            // Also when the answer to the last step was lost.
            Ok(r) if accepted && r.running == number => return Ok(()),
            Ok(r) if r.refusal == 0 && args.first() == Some(&update::INSTALL) => return Ok(()),
            // After a break the device has something else, or nothing.
            Ok(r) if args.is_empty() && r.coming != number => {
                // Somebody else has started with another release. The last one counts.
                if r.coming != 0 {
                    return Err("updating".into());
                }
                // Everything was there, so it was installed. If the old firmware is back already, the
                // new one failed, and nobody asked for a second try.
                if most as usize == image.len() {
                    return Ok(());
                }
                args = begin.clone();
                continue;
            }
            Ok(r) if r.refusal == 0 => {
                accepted = true;
                if r.received > most {
                    (most, moved) = (r.received, Instant::now());
                    hub.job_moves(id, most);
                }
                args = match image.get(r.received as usize..).and_then(|rest| rest.chunks(PIECE).next()) {
                    Some(piece) => [&step(update::WRITE, number), &r.received.to_le_bytes()[..], piece].concat(),
                    None => step(update::INSTALL, number),
                };
                continue;
            }
            Ok(r) if r.refusal == Refusal::Busy as u8 => 500,
            Ok(r) if r.refusal == Refusal::Unexpected as u8 && args != begin => {
                args.clear();
                500
            }
            Ok(r) => return refused(&r),
            Err(e) if matches!(e.as_str(), "unsupported" | "bad_request" | "unknown_device") => return Err(e),
            // The connection is gone. The device tells where to go on.
            Err(_) => {
                args = if accepted { Vec::new() } else { begin.clone() };
                1000
            }
        };
        thread::sleep(Duration::from_millis(pause));
    }
    Err("lost".into())
}
