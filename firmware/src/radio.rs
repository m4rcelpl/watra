//! Wi-Fi and Bluetooth: the vendor driver below, our own IP and BLE stacks on top.

use alloc::{boxed::Box, rc::Rc, string::String, vec, vec::Vec};
use core::{
    cell::RefCell,
    future::{Future, poll_fn},
    pin::{Pin, pin},
    task::{Context, Poll, Waker},
};
use esp_hal::peripherals::{BT, WIFI};
use esp_radio::{
    ble::{self, controller::BleConnector},
    wifi::{
        AuthenticationMethod, AuthenticationMethodConfig, Config, ConnectionError, ControllerConfig, Interface,
        WifiController,
        ap::AccessPointConfig,
        scan::ScanConfig,
        sta::{ScanMethod, StationConfig},
    },
};
use watra_net::{Endpoint, Service, Stack};
use watra_node::{AccessPoint, Net, NoDownload, config};
use watra_panel::tunnel::{self, Line};
use watra_proto::{
    UDP_PORT,
    crypto::{Key, Random},
    frag,
    msg::NetState,
    msg::UNKNOWN,
};
use watra_tunnel::{Client, Credentials};

use crate::platform::{now_ms, random_key};

/// Shared by the connection task and the rest of the firmware.
#[derive(Default)]
struct Shared {
    wanted: Option<config::Wifi>,
    /// Grows with every change of `wanted`.
    version: u32,
    /// Name of the network that the device makes itself, for the first setup.
    own: Option<String>,
    linked: bool,
    failure: String,
    rssi: Option<i32>,
    scan_wanted: bool,
    scan: Option<Vec<AccessPoint>>,
}

/// One side of the radio, with an address of its own.
struct Side {
    port: Interface,
    stack: Stack,
    panel: watra_panel::Panel,
}

impl Side {
    fn new(port: Interface) -> Self {
        Self { stack: Stack::new(port.mac_address(), UDP_PORT, watra_panel::PORT), port, panel: Default::default() }
    }

    fn poll(&mut self, now: u64, received: &mut dyn FnMut(Endpoint, &[u8])) {
        let Self { port, stack, .. } = self;
        stack.poll(now, &mut |f: &[u8]| transmit(port, f));
        // Leave the rest for the next round, so a flood cannot stop the other links.
        for _ in 0..16 {
            let Some((rx, _)) = port.receive() else { break };
            let frame = rx.consume_token(|f| f.to_vec());
            if let Some((from, data)) = stack.receive(now, &frame, &mut |f: &[u8]| transmit(port, f)) {
                received(from, data);
            }
        }
    }

    fn poll_web(&mut self, on: bool, portal: bool) -> Vec<FromWeb> {
        self.stack.serve(on);
        let packets = self.panel.poll(&mut self.stack.tcp, portal);
        packets.into_iter().map(|packet| FromWeb { packet, portal }).collect()
    }
}

/// A packet from a browser, and on which side it came.
pub struct FromWeb {
    pub packet: watra_panel::Packet,
    /// In the network that the device makes itself.
    pub portal: bool,
}

pub struct Wifi {
    /// In the network of the house.
    home: Side,
    /// In the network that the device makes itself.
    own: Side,
    random: Random,
    shared: Rc<RefCell<Shared>>,
    /// None until the radio starts.
    task: Option<Pin<Box<dyn Future<Output = ()>>>>,
    linked: bool,
    tunnel: Client,
    download: watra_tunnel::download::Download,
    tunnel_to: Option<config::Tunnel>,
    /// Last address the hub proved to own.
    pub hub: Option<Endpoint>,
    /// Source of the packet being handled right now.
    pub answer_to: Option<Endpoint>,
}

fn transmit(port: &mut Interface, frame: &[u8]) -> bool {
    let Some(token) = port.transmit() else { return false };
    token.consume_token(frame.len(), |buf| buf.copy_from_slice(frame));
    true
}

impl Wifi {
    /// Everything but the radio, so that the rest of the device does not depend on it.
    /// `random` is for the numbers that the network needs.
    pub fn new(random: Random) -> Self {
        Self {
            random,
            home: Side::new(Interface::station()),
            own: Side::new(Interface::access_point()),
            shared: Default::default(),
            task: None,
            linked: false,
            tunnel: Client::default(),
            download: Default::default(),
            tunnel_to: None,
            hub: None,
            answer_to: None,
        }
    }

    /// Panics when the radio does not work, see [`crate::starts`].
    pub fn start(&mut self, device: WIFI<'static>) {
        // With its own network from the first moment, because adding that later starts the radio again.
        let own = self.shared.borrow().own.clone();
        let config =
            ControllerConfig::default().with_initial_config(radio_config(StationConfig::default(), own.as_deref()));
        let controller = WifiController::new(device, config).expect("Wi-Fi starts");
        self.task = Some(Box::pin(connection(controller, self.shared.clone(), own)));
    }

    pub fn mac(&self) -> [u8; 6] {
        self.home.port.mac_address()
    }

    /// The device is found under this name in `.local`.
    pub fn set_name(&mut self, name: String) {
        self.home.stack.name = name;
    }

    /// Makes a network with this name, or ends it.
    pub fn host(&mut self, on: bool, name: &str) {
        let mut s = self.shared.borrow_mut();
        if on == s.own.is_some() {
            return;
        }
        s.own = on.then(|| name.into());
        if on {
            self.own.stack.host_up(random_key(&mut self.random));
        } else {
            self.own.stack.link_down();
        }
    }

    /// Serves the web panel, at home and in the network of the device, and returns the packets of the
    /// browsers. Each of them needs an answer before the next call.
    pub fn poll_web(&mut self, home: bool, setup: bool) -> Vec<FromWeb> {
        let hosting = self.shared.borrow().own.is_some();
        let mut packets = self.home.poll_web(home, false);
        packets.extend(self.own.poll_web(setup && hosting, true));
        packets
    }

    pub fn answer_web(&mut self, to: &FromWeb, answer: Option<Vec<u8>>) {
        let side = if to.portal { &mut self.own } else { &mut self.home };
        to.packet.answer(&mut side.stack.tcp, answer);
    }

    /// The same for Apple Home, only in the network of the house.
    pub fn poll_apple(&mut self, now: u64, server: &mut watra_hap::Server) {
        watra_panel::apple::poll(&mut self.home.stack.streams, server, now);
    }

    pub fn offer(&mut self, service: Option<Service>) {
        self.home.stack.offer(service);
    }

    /// Starts anew with these settings.
    pub fn apply_tunnel(&mut self, to: Option<&config::Tunnel>) {
        self.stop_tunnel();
        self.tunnel_to = to.cloned();
    }

    pub fn download(
        &mut self,
        target: Option<(u32, u32)>,
        random: &mut impl FnMut() -> Key,
    ) -> Result<Option<Vec<u8>>, NoDownload> {
        let Side { port, stack, .. } = &mut self.home;
        let now = now_ms();
        let connected = stack.ip().is_some();
        let mut line = Line { dial: &mut stack.download, tcp: &mut stack.tcp, now, tx: |f: &[u8]| transmit(port, f) };
        let Some((number, size)) = target else {
            self.download.stop(&mut line);
            return Ok(None);
        };
        if !connected {
            return Err(NoDownload::Failed);
        }
        let board = include_str!("../boards.txt")
            .lines()
            .filter_map(|s| s.split_once(' '))
            .find(|(_, model)| *model == crate::board::MODEL)
            .ok_or(NoDownload::Failed)?
            .0;
        self.download.poll(now, board, number, size, random, &mut line).map_err(|why| match why.as_ref() {
            watra_tunnel::download::MISSING => NoDownload::Missing,
            watra_tunnel::tls::NO_MEMORY => NoDownload::Memory,
            _ => NoDownload::Failed,
        })
    }

    fn stop_tunnel(&mut self) {
        let Self { home: Side { port, stack, .. }, tunnel, .. } = self;
        tunnel.stop(&mut Line {
            dial: &mut stack.dial,
            tcp: &mut stack.tcp,
            now: now_ms(),
            tx: |f: &[u8]| transmit(port, f),
        });
    }

    /// The same for browsers that come from the internet. Every packet comes with the number
    /// for [`Wifi::answer_tunnel`].
    pub fn poll_tunnel(&mut self, now: u64, on: bool, random: &mut dyn FnMut() -> Key) -> Vec<(u32, Vec<u8>)> {
        let Self { home: Side { port, stack, .. }, tunnel, tunnel_to, .. } = self;
        let Some(to) = tunnel_to.as_ref().filter(|_| on && stack.ip().is_some()) else {
            self.stop_tunnel();
            return Vec::new();
        };
        let to = Credentials { account: &to.account, secret: &to.secret, id: &to.id };
        tunnel::poll(
            tunnel,
            now,
            to,
            random,
            &mut Line { dial: &mut stack.dial, tcp: &mut stack.tcp, now, tx: |f: &[u8]| transmit(port, f) },
        )
    }

    pub fn answer_tunnel(&mut self, stream: u32, answer: Option<Vec<u8>>) {
        tunnel::answer(&mut self.tunnel, stream, answer);
    }

    pub fn apply(&mut self, wifi: Option<&config::Wifi>) {
        let mut s = self.shared.borrow_mut();
        s.wanted = wifi.cloned();
        s.version += 1;
        s.failure.clear();
        // Nobody may take the old address for a success of the new settings.
        (s.linked, self.linked) = (false, false);
        self.home.stack.link_down();
        self.hub = None;
    }

    pub fn scan(&mut self) {
        self.shared.borrow_mut().scan_wanted = true;
    }

    pub fn scan_result(&mut self) -> Option<Vec<AccessPoint>> {
        let mut s = self.shared.borrow_mut();
        if self.task.is_none() && core::mem::take(&mut s.scan_wanted) {
            return Some(Vec::new());
        }
        s.scan.take()
    }

    pub fn rssi(&self) -> i32 {
        self.shared.borrow().rssi.unwrap_or(UNKNOWN)
    }

    pub fn net(&self) -> Net {
        let s = self.shared.borrow();
        let ip = self.home.stack.ip();
        let state = match (&s.wanted, ip) {
            (None, _) => NetState::Off,
            (_, Some(_)) => NetState::Online,
            _ if !s.failure.is_empty() || self.task.is_none() => NetState::Failed,
            _ => NetState::Connecting,
        };
        Net {
            state,
            ip: ip.unwrap_or_default(),
            ssid: s.wanted.as_ref().map(|w| w.ssid.clone()).unwrap_or_default(),
            detail: if self.task.is_none() { "RadioFailed".into() } else { s.failure.clone() },
            tunnel: self.tunnel.state(),
            tunnel_detail: self.tunnel.failure.clone().into_owned(),
        }
    }

    pub fn send(&mut self, packet: &[u8]) {
        if let Some(to) = self.answer_to.or(self.hub) {
            let Side { port, stack, .. } = &mut self.home;
            stack.send(to, packet, &mut |f: &[u8]| transmit(port, f));
        }
    }

    pub fn poll(&mut self, now: u64, received: &mut dyn FnMut(Endpoint, &[u8])) {
        // The loop comes back every millisecond, so the task needs no wake-ups.
        if let Some(task) = &mut self.task {
            let _ = task.as_mut().poll(&mut Context::from_waker(Waker::noop()));
        }

        let linked = self.shared.borrow().linked;
        if linked != self.linked {
            self.linked = linked;
            if linked {
                self.home.stack.link_up(now, random_key(&mut self.random));
            } else {
                self.home.stack.link_down();
                self.hub = None;
            }
        }

        self.home.poll(now, received);
        // No hub lives there.
        self.own.poll(now, &mut |_, _| ());
    }
}

/// Lets the main loop run once.
async fn next_round() {
    let mut waited = false;
    poll_fn(|_| if core::mem::replace(&mut waited, true) { Poll::Ready(()) } else { Poll::Pending }).await
}

async fn timeout<T>(ms: u64, f: impl Future<Output = T>) -> Option<T> {
    let end = now_ms() + ms;
    let mut f = pin!(f);
    poll_fn(|cx| match f.as_mut().poll(cx) {
        Poll::Ready(v) => Poll::Ready(Some(v)),
        Poll::Pending if now_ms() >= end => Poll::Ready(None),
        Poll::Pending => Poll::Pending,
    })
    .await
}

/// Keeps the station connected to the wanted network, and makes the own one when asked to.
async fn connection(mut wifi: WifiController<'static>, shared: Rc<RefCell<Shared>>, mut hosting: Option<String>) {
    // None after a change that ended the connection.
    let mut applied = Some(0);
    let (mut retry_at, mut retry_ms) = (0, 1000);
    let mut next_rssi = 0;
    loop {
        next_round().await;
        let now = now_ms();

        if core::mem::take(&mut shared.borrow_mut().scan_wanted) {
            let found = timeout(12_000, wifi.scan_async(&ScanConfig::default().with_max(24))).await;
            shared.borrow_mut().scan = Some(access_points(found));
            continue;
        }

        let (wanted, version, own) = {
            let s = shared.borrow();
            (s.wanted.clone(), s.version, s.own.clone())
        };
        if own != hosting {
            // This starts the radio anew.
            let done = wifi.set_config(&radio_config(StationConfig::default(), own.as_deref()));
            if let Err(e) = done {
                shared.borrow_mut().failure = alloc::format!("{e:?}");
            }
            (applied, hosting) = (None, own);
            continue;
        }
        if wifi.is_connected() && Some(version) == applied {
            if now >= next_rssi {
                next_rssi = now + 2000;
                shared.borrow_mut().rssi = wifi.rssi().ok();
            }
            continue;
        }
        {
            let mut s = shared.borrow_mut();
            if s.linked {
                // The connection was lost, not changed: try again at once.
                (retry_at, retry_ms) = (0, 1000);
            }
            (s.linked, s.rssi) = (false, None);
        }
        if Some(version) != applied {
            applied = Some(version);
            (retry_at, retry_ms) = (0, 1000);
            let _ = timeout(3000, wifi.disconnect_async()).await;
        }
        let Some(wanted) = wanted else { continue };
        if now < retry_at {
            continue;
        }
        let result = connect(&mut wifi, &wanted, hosting.as_deref()).await;
        let mut s = shared.borrow_mut();
        if s.version != version {
            continue;
        }
        match result {
            Ok(()) => {
                s.linked = true;
                s.failure.clear();
            }
            Err(why) => {
                s.failure = why;
                retry_at = now_ms() + retry_ms;
                retry_ms = (retry_ms * 2).min(30_000);
            }
        }
    }
}

fn radio_config(station: StationConfig, own: Option<&str>) -> Config {
    match own.and_then(|name| name.try_into().ok()) {
        // Open on purpose: there is no place on the device to show a password.
        Some(name) => {
            let own = AccessPointConfig::default().with_ssid(name).with_max_connections(4);
            Config::AccessPointStation(station, own)
        }
        None => Config::Station(station),
    }
}

async fn connect(wifi: &mut WifiController<'static>, to: &config::Wifi, own: Option<&str>) -> Result<(), String> {
    let invalid = |_| String::from("InvalidSettings");
    // At least WPA2: a fake access point with weaker security is refused.
    let authentication = if to.password.is_empty() {
        AuthenticationMethodConfig::Open
    } else {
        AuthenticationMethodConfig::Wpa2Personal(to.password.as_str().try_into().map_err(invalid)?)
    };
    // Several access points of one network may share the name. The default takes the first
    // one it hears, even a distant one, so look at all channels and take the strongest.
    let station = StationConfig::default()
        .with_scan_method(ScanMethod::AllChannels)
        .with_ssid(to.ssid.as_str().try_into().map_err(|_| String::from("InvalidSettings"))?)
        .with_authentication(authentication);
    wifi.set_config(&radio_config(station, own)).map_err(|e| alloc::format!("{e:?}"))?;
    match timeout(20_000, wifi.connect_async()).await {
        Some(Ok(_)) => Ok(()),
        Some(Err(ConnectionError::Failed(info))) => Err(alloc::format!("{:?}", info.reason)),
        Some(Err(e)) => Err(alloc::format!("{e:?}")),
        None => Err("Timeout".into()),
    }
}

fn access_points<E>(found: Option<Result<Vec<esp_radio::wifi::scan::AccessPointInfo>, E>>) -> Vec<AccessPoint> {
    let mut list: Vec<AccessPoint> = Vec::new();
    for ap in found.and_then(Result::ok).unwrap_or_default() {
        let ssid = ap.ssid.as_str();
        // One entry per name, the strongest first: that is the order of the driver.
        if !ssid.is_empty() && !list.iter().any(|x| x.ssid == ssid) {
            let secured = ap.auth_method != Some(AuthenticationMethod::None);
            list.push(AccessPoint { ssid: ssid.into(), rssi: ap.signal_strength, secured });
        }
    }
    list
}

pub struct Ble {
    /// None until the radio starts.
    hci: Option<BleConnector<'static>>,
    host: watra_ble::Peripheral,
    /// Packets being put together, one for each connection.
    joiners: Vec<(u16, Box<frag::Joiner>)>,
    buf: Vec<u8>,
    /// The connection of the hub.
    pub hub: Option<u16>,
    /// Source of the packet being handled right now.
    pub answer_to: Option<u16>,
}

impl Ble {
    pub fn new(name: &str) -> Self {
        Self {
            hci: None,
            host: watra_ble::Peripheral::new(name),
            joiners: Vec::new(),
            buf: vec![0; 300],
            hub: None,
            answer_to: None,
        }
    }

    /// Panics when the radio does not work, see [`crate::starts`].
    pub fn start(&mut self, device: BT<'static>) {
        let config = ble::Config::default().with_max_connections(watra_ble::CONNECTIONS as u16);
        self.hci = Some(BleConnector::new(device, config).expect("Bluetooth starts"));
    }

    pub fn send(&mut self, packet: &[u8]) {
        if let Some(to) = self.answer_to.or(self.hub) {
            self.send_to(to, packet);
        }
    }

    pub fn send_to(&mut self, conn: u16, packet: &[u8]) {
        let Self { hci: Some(hci), host, .. } = self else { return };
        let Some(size) = host.piece_len(conn) else { return };
        if !host.fits(conn, packet.len()) {
            return;
        }
        frag::split(packet, size, |head, data| host.notify(conn, head, data, &mut write(hci)));
    }

    /// Call after a packet that proved who sent it.
    pub fn trust(&mut self, conn: u16, who: [u8; 4]) {
        self.host.trust(conn, who, now_ms());
    }

    pub fn poll(&mut self, now: u64, on: bool, received: &mut dyn FnMut(u16, &[u8])) {
        let Self { hci: Some(hci), host, joiners, buf, .. } = self else { return };
        match (on, host.is_started()) {
            (true, false) => host.start(&mut write(hci)),
            (false, true) => host.stop(&mut write(hci)),
            _ => (),
        }
        host.poll(now, &mut write(hci));
        joiners.retain(|(conn, _)| host.is_connected(*conn));
        for _ in 0..16 {
            let Ok(len) = hci.next(buf) else { continue };
            if len == 0 {
                break;
            }
            host.receive(now, &buf[..len], &mut write(hci), &mut |conn, piece: &[u8]| {
                let at = joiners.iter().position(|j| j.0 == conn).unwrap_or_else(|| {
                    joiners.push((conn, Box::default()));
                    joiners.len() - 1
                });
                if let Some(packet) = joiners[at].1.feed(piece) {
                    received(conn, packet);
                }
            });
        }
    }
}

fn write<'a>(hci: &'a mut BleConnector<'static>) -> impl FnMut(&[u8]) + 'a {
    |mut packet| {
        while !packet.is_empty() {
            match hci.write(packet) {
                Ok(n) if n > 0 => packet = &packet[n..],
                _ => return,
            }
        }
    }
}
