//! The Watra hub.

mod ble;
mod core;
mod flash;
mod http;
mod json;
mod store;
mod udp;
mod usb;

use std::{env, path::PathBuf, process::ExitCode, sync::Arc, thread, time::Duration};

const HELP: &str = "\
Usage: watra [options]
  --port <n>        port of the front end on this computer (8420)
  --data <dir>      keys and settings (~/.watra)
  --web <dir>       serve the front end from a directory instead of the built-in copy
  --firmware <dir>  source of the firmware, for writing it to new boards (firmware)
  --bridge <app>    Bluetooth helper (bridge/macos/build/WatraBluetooth.app)
  --simulator <s>   also connect to a simulated device on a Unix socket";

struct Options {
    port: u16,
    data: PathBuf,
    web: Option<PathBuf>,
    firmware: PathBuf,
    bridge: PathBuf,
    simulator: Option<PathBuf>,
}

fn options() -> Result<Options, String> {
    let home = env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let mut o = Options {
        port: 8420,
        data: home.join(".watra"),
        web: None,
        firmware: "firmware".into(),
        bridge: "bridge/macos/build/WatraBluetooth.app".into(),
        simulator: None,
    };
    let mut args = env::args().skip(1);
    while let Some(name) = args.next() {
        if name == "--help" {
            return Err(HELP.into());
        }
        let value = args.next().ok_or(HELP)?;
        match name.as_str() {
            "--port" => o.port = value.parse().map_err(|_| "--port needs a number")?,
            "--data" => o.data = value.into(),
            "--web" => o.web = Some(value.into()),
            "--firmware" => o.firmware = value.into(),
            "--bridge" => o.bridge = value.into(),
            "--simulator" => o.simulator = Some(value.into()),
            _ => return Err(HELP.into()),
        }
    }
    Ok(o)
}

fn run(o: Options) -> std::io::Result<()> {
    let store = store::Store::open(&o.data)?;
    let key = store.access_key()?;
    let socket = store.path("bluetooth.sock");
    let hub = Arc::new(core::Hub::new(store)?);

    udp::start(&hub)?;
    let h = hub.clone();
    thread::spawn(move || usb::run(h));
    if cfg!(target_os = "macos") {
        let h = hub.clone();
        thread::spawn(move || ble::keep_running(h, socket, o.bridge));
    }
    if let Some(path) = o.simulator {
        let h = hub.clone();
        thread::spawn(move || usb::simulator(&h, &path));
    }
    let h = hub.clone();
    thread::spawn(move || {
        loop {
            h.tick();
            thread::sleep(Duration::from_millis(50));
        }
    });

    // The key is behind '#', so the browser never sends it in an address.
    println!("Watra: http://127.0.0.1:{}/#key={}", o.port, store::hex(&key));
    http::run(http::Server { hub, key, port: o.port, firmware: o.firmware, web: o.web })
}

fn main() -> ExitCode {
    match options().map_err(|e| e.to_string()).and_then(|o| run(o).map_err(|e| format!("watra: {e}"))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
