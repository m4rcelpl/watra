//! Wi-Fi and Bluetooth: the vendor driver below, our own IP and BLE stacks on top.

use alloc::{boxed::Box, rc::Rc, string::String, vec, vec::Vec};
use core::{
    cell::RefCell,
    future::{Future, poll_fn},
    pin::{Pin, pin},
    task::{Context, Poll, Waker},
};
use esp_hal::{
    peripherals::{BT, WIFI},
    rng::Rng,
};
use esp_radio::{
    ble::controller::BleConnector,
    wifi::{
        AuthenticationMethod, AuthenticationMethodConfig, Config, ConnectionError, Interface, WifiController,
        scan::ScanConfig,
        sta::{ScanMethod, StationConfig},
    },
};
use watra_net::{Endpoint, Stack};
use watra_node::{AccessPoint, Net, config};
use watra_panel::tunnel::{self, Line};
use watra_proto::{UDP_PORT, crypto::Key, frag, msg::NetState, msg::UNKNOWN};
use watra_tunnel::{Client, Credentials};

use crate::platform::now_ms;

/// Shared by the connection task and the rest of the firmware.
#[derive(Default)]
struct Shared {
    wanted: Option<config::Wifi>,
    /// Grows with every change of `wanted`.
    version: u32,
    linked: bool,
    failure: String,
    rssi: Option<i32>,
    scan_wanted: bool,
    scan: Option<Vec<AccessPoint>>,
}

pub struct Wifi {
    port: Interface,
    stack: Stack,
    shared: Rc<RefCell<Shared>>,
    task: Pin<Box<dyn Future<Output = ()>>>,
    linked: bool,
    tunnel: Client,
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
    pub fn new(device: WIFI<'static>) -> Self {
        let port = Interface::station();
        let controller = WifiController::new(device, Default::default()).expect("Wi-Fi starts");
        let shared = Rc::new(RefCell::new(Shared::default()));
        Self {
            stack: Stack::new(port.mac_address(), UDP_PORT, watra_panel::PORT),
            port,
            task: Box::pin(connection(controller, shared.clone())),
            shared,
            linked: false,
            tunnel: Client::default(),
            tunnel_to: None,
            hub: None,
            answer_to: None,
        }
    }

    pub fn mac(&self) -> [u8; 6] {
        self.port.mac_address()
    }

    /// The device is found under this name in `.local`.
    pub fn set_name(&mut self, name: String) {
        self.stack.name = name;
    }

    /// Serves the web panel and returns the packets of the browsers. Each of them needs
    /// an answer before the next call.
    pub fn poll_web(&mut self, on: bool) -> Vec<watra_panel::Packet> {
        self.stack.serve(on);
        watra_panel::poll(&mut self.stack.tcp)
    }

    pub fn answer_web(&mut self, to: &watra_panel::Packet, answer: Option<Vec<u8>>) {
        to.answer(&mut self.stack.tcp, answer);
    }

    /// Starts anew with these settings.
    pub fn apply_tunnel(&mut self, to: Option<&config::Tunnel>) {
        self.stop_tunnel();
        self.tunnel_to = to.cloned();
    }

    fn stop_tunnel(&mut self) {
        let Self { port, stack, tunnel, .. } = self;
        tunnel.stop(&mut Line { stack, now: now_ms(), tx: |f: &[u8]| transmit(port, f) });
    }

    /// The same for browsers that come from the internet. Every packet comes with the number
    /// for [`Wifi::answer_tunnel`].
    pub fn poll_tunnel(&mut self, now: u64, on: bool, random: &mut dyn FnMut() -> Key) -> Vec<(u32, Vec<u8>)> {
        let Self { port, stack, tunnel, tunnel_to, .. } = self;
        let Some(to) = tunnel_to.as_ref().filter(|_| on && stack.ip().is_some()) else {
            self.stop_tunnel();
            return Vec::new();
        };
        let to = Credentials { account: &to.account, secret: &to.secret, id: &to.id };
        tunnel::poll(tunnel, now, to, random, &mut Line { stack, now, tx: |f: &[u8]| transmit(port, f) })
    }

    pub fn answer_tunnel(&mut self, stream: u32, answer: Option<Vec<u8>>) {
        tunnel::answer(&mut self.tunnel, stream, answer);
    }

    pub fn apply(&mut self, wifi: Option<&config::Wifi>) {
        let mut s = self.shared.borrow_mut();
        s.wanted = wifi.cloned();
        s.version += 1;
        s.failure.clear();
    }

    pub fn scan(&mut self) {
        self.shared.borrow_mut().scan_wanted = true;
    }

    pub fn scan_result(&mut self) -> Option<Vec<AccessPoint>> {
        self.shared.borrow_mut().scan.take()
    }

    pub fn rssi(&self) -> i32 {
        self.shared.borrow().rssi.unwrap_or(UNKNOWN)
    }

    pub fn net(&self) -> Net {
        let s = self.shared.borrow();
        let ip = self.stack.ip();
        let state = match (&s.wanted, ip) {
            (None, _) => NetState::Off,
            (_, Some(_)) => NetState::Online,
            _ if !s.failure.is_empty() => NetState::Failed,
            _ => NetState::Connecting,
        };
        Net {
            state,
            ip: ip.unwrap_or_default(),
            ssid: s.wanted.as_ref().map(|w| w.ssid.clone()).unwrap_or_default(),
            detail: s.failure.clone(),
            tunnel: self.tunnel.state(),
            tunnel_detail: self.tunnel.failure.clone().into_owned(),
        }
    }

    pub fn send(&mut self, packet: &[u8]) {
        if let Some(to) = self.answer_to.or(self.hub) {
            self.stack.send(to, packet, &mut |f: &[u8]| transmit(&mut self.port, f));
        }
    }

    pub fn poll(&mut self, now: u64, received: &mut dyn FnMut(Endpoint, &[u8])) {
        // The loop comes back every millisecond, so the task needs no wake-ups.
        let _ = self.task.as_mut().poll(&mut Context::from_waker(Waker::noop()));

        let linked = self.shared.borrow().linked;
        if linked != self.linked {
            self.linked = linked;
            if linked {
                self.stack.link_up(now, Rng::new().random());
            } else {
                self.stack.link_down();
                self.hub = None;
            }
        }

        let port = &mut self.port;
        self.stack.poll(now, &mut |f: &[u8]| transmit(port, f));
        // Leave the rest for the next round, so a flood cannot stop the other links.
        for _ in 0..16 {
            let Some((rx, _)) = port.receive() else { break };
            let frame = rx.consume_token(|f| f.to_vec());
            if let Some((from, data)) = self.stack.receive(now, &frame, &mut |f: &[u8]| transmit(port, f)) {
                received(from, data);
            }
        }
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

/// Keeps the station connected to the wanted network.
async fn connection(mut wifi: WifiController<'static>, shared: Rc<RefCell<Shared>>) {
    let mut applied = 0;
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

        let (wanted, version) = {
            let s = shared.borrow();
            (s.wanted.clone(), s.version)
        };
        if wifi.is_connected() && version == applied {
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
        if version != applied {
            applied = version;
            (retry_at, retry_ms) = (0, 1000);
            let _ = timeout(3000, wifi.disconnect_async()).await;
        }
        let Some(wanted) = wanted else { continue };
        if now < retry_at {
            continue;
        }
        let result = connect(&mut wifi, &wanted).await;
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

async fn connect(wifi: &mut WifiController<'static>, to: &config::Wifi) -> Result<(), String> {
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
    wifi.set_config(&Config::Station(station)).map_err(|e| alloc::format!("{e:?}"))?;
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
    hci: BleConnector<'static>,
    host: watra_ble::Peripheral,
    joiner: Box<frag::Joiner>,
    buf: Vec<u8>,
}

impl Ble {
    pub fn new(device: BT<'static>) -> Self {
        Self {
            hci: BleConnector::new(device, Default::default()).expect("Bluetooth starts"),
            host: watra_ble::Peripheral::new("Watra"),
            joiner: Box::default(),
            buf: vec![0; 300],
        }
    }

    pub fn set_name(&mut self, name: &str) {
        self.host = watra_ble::Peripheral::new(name);
    }

    pub fn send(&mut self, packet: &[u8]) {
        let Some(size) = self.host.piece_len() else { return };
        if packet.len().div_ceil(size - 1) > self.host.room() {
            return;
        }
        let Self { hci, host, .. } = self;
        frag::split(packet, size, |head, data| host.notify(head, data, &mut write(hci)));
    }

    pub fn poll(&mut self, now: u64, authenticated: bool, received: &mut dyn FnMut(&[u8])) {
        let Self { hci, host, joiner, buf } = self;
        if !host.is_started() {
            host.start(&mut write(hci));
        }
        host.poll(now, authenticated, &mut write(hci));
        for _ in 0..16 {
            let Ok(len) = hci.next(buf) else { continue };
            if len == 0 {
                break;
            }
            host.receive(now, &buf[..len], &mut write(hci), &mut |piece: &[u8]| {
                if let Some(packet) = joiner.feed(piece) {
                    received(packet);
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
