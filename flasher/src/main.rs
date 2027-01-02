#![forbid(unsafe_code)]
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use rune::{
    App, AppHandle, AppSpec, CloseResponse, Color, Cx, El, FileDialogOptions, Icon, QuitResponse, ScrollSpec, TextEdit,
    TextStyle, Tx, col, el, icon, row, text, text_input,
};
use std::{path::PathBuf, thread, time::Duration};
mod device;
use device::{Job, Port, ports};
use watra_flash::flash::boards;

static LOGO: Icon = Icon::svg("Watra", include_str!("../../web/icon.svg"));

#[derive(Default)]
struct State {
    handle: Option<AppHandle<State>>,
    en: bool,
    network: bool,
    ports: Vec<Port>,
    selected: Option<Port>,
    board: Option<&'static str>,
    update: bool,
    file: Option<PathBuf>,
    advanced: bool,
    /// The settings, and then the address in the network.
    fields: [TextEdit; 6],
    busy: bool,
    percent: Option<usize>,
    status: String,
    scan_error: bool,
}

impl State {
    fn new() -> Self {
        Self {
            fields: std::array::from_fn(|i| {
                if (2..5).contains(&i) { TextEdit::default().secure() } else { TextEdit::default() }
            }),
            ..Default::default()
        }
    }
    fn scan(&mut self, found: Result<Vec<Port>, String>) -> bool {
        if self.busy {
            return false;
        }
        let error = found.is_err();
        let list = found.unwrap_or_default();
        if self.ports == list && self.scan_error == error {
            return false;
        }
        self.scan_error = error;
        if self.selected.as_ref().is_some_and(|p| !list.contains(p)) {
            self.selected = None;
        }
        self.ports = list;
        true
    }
    /// Firmware in the network can only bring signed releases, because nothing else may replace it.
    fn updates(&self) -> bool {
        self.network || self.update
    }
    /// None while something is missing.
    fn job(&self) -> Option<Job> {
        let file = self.file.clone()?;
        if self.network {
            let address = self.fields[5].text.trim().to_string();
            return (!address.is_empty()).then_some(Job::Network { address, file });
        }
        let fields =
            std::array::from_fn(|i| if self.advanced { self.fields[i].text.to_string() } else { String::new() });
        Some(Job::Usb { port: Box::new(self.selected.clone()?), board: self.board?, file, update: self.update, fields })
    }
    fn start(&mut self) {
        if self.busy {
            return;
        }
        let (Some(handle), Some(job)) = (self.handle.clone(), self.job()) else { return };
        self.busy = true;
        self.percent = None;
        self.status = "check".into();
        thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                job.run(|stage, percent| {
                    handle.update(move |s, _| {
                        s.status = stage.into();
                        s.percent = percent;
                    })
                })
            }));
            handle.update(move |s, _| {
                s.busy = false;
                s.status = match result {
                    Ok(Ok(())) => "ok".into(),
                    Ok(Err(e)) => e,
                    Err(_) => "failure".into(),
                };
                if s.status == "ok" {
                    let address = std::mem::take(&mut s.fields[5]);
                    s.fields = State::new().fields;
                    s.fields[5] = address;
                    s.advanced = false;
                }
            });
        });
    }
}
fn message(code: &str, en: bool) -> &'static str {
    let (pl, eng) = match code {
        "check" => ("Sprawdzam plik…", "Checking file…"),
        "write" => ("Sprawdzam płytkę i wgrywam system…", "Checking board and writing firmware…"),
        "verify" => ("Sprawdzam zapis…", "Verifying flash…"),
        "boot" => ("Czekam na odpowiedź płytki…", "Waiting for the board…"),
        "update" => ("Wysyłam nową wersję…", "Sending the new version…"),
        "trial" => ("Sprawdzam nową wersję…", "Checking the new version…"),
        "connect" => ("Łączę się z płytką…", "Connecting to the board…"),
        "address" => (
            "Płytka nie odpowiada. Zatrzymaj Hub, sprawdź adres i czy jest sparowana z tym komputerem.",
            "The board does not answer. Stop the hub, check the address and that it is paired with this computer.",
        ),
        "unpaired" => {
            ("Najpierw sparuj płytkę z tym komputerem przez USB.", "First pair the board with this computer over USB.")
        }
        "lost" => (
            "Utracono połączenie. Niepotwierdzona wersja zostanie cofnięta po 10 minutach.",
            "Connection lost. An unconfirmed version is rolled back after 10 minutes.",
        ),
        "setup" => ("Zapisuję ustawienia…", "Applying settings…"),
        "ok" => ("Gotowe. Płytka działa.", "Done. The board is running."),
        "file" => ("Nie można odczytać obrazu. Sprawdź plik i tryb.", "Cannot read image. Check the file and mode."),
        "signature" => ("Sprawdź podpis wydania i model płytki.", "Check the release signature and board model."),
        "model" | "other_model" => ("Plik jest dla innego modelu.", "File is for another model."),
        "chip" => {
            ("Wymagany ESP32-C6 z co najmniej 4 MB. Sprawdź USB.", "Requires ESP32-C6 with at least 4 MB. Check USB.")
        }
        "failed_write" => ("Błąd zapisu. Ponów pełną instalację.", "Write failed. Retry the full install."),
        "port" => ("Brak odpowiedzi. Zatrzymaj Hub i sprawdź USB.", "No response. Stop the hub and check USB."),
        "failed_setup" => {
            ("Wgrano. Nie udało się zastosować wszystkich ustawień.", "Installed. Some settings could not be applied.")
        }
        "pair" => ("Sprawdź parowanie z Hubem na tym komputerze.", "Check pairing with the hub on this computer."),
        "store" => ("Nie można otworzyć danych Huba.", "Cannot open hub data."),
        "weak" => (
            "PIN i hasło Bluetooth wymagają min. 6 znaków bez prostych sekwencji.",
            "Use at least 6 characters without simple sequences for PIN and Bluetooth.",
        ),
        "settings" => (
            "Sprawdź nazwę (48 bajtów), SSID (32) i hasło Wi-Fi (8–63 lub puste).",
            "Check name (48 bytes), SSID (32) and Wi-Fi password (8–63 or empty).",
        ),
        "wifi" => {
            ("Wgrano. Wi-Fi nie działa. Sieć nie została zapisana.", "Installed. Wi-Fi failed. Network was not saved.")
        }
        "old_release" => ("Wybierz nowsze wydanie.", "Choose a newer release."),
        "went_back" => ("Płytka wróciła do poprzedniej wersji.", "The board reverted to the previous version."),
        _ => (
            "Operacja nie powiodła się. Sprawdź plik i połączenie.",
            "Operation failed. Check the file and connection.",
        ),
    };
    if en { eng } else { pl }
}

fn label(t: impl Into<String>, size: f32, weight: f32, color: Color) -> El {
    text(t.into()).font(TextStyle::new(size, weight)).color(color)
}
fn button(key: &str, title: &str, fg: Color, bg: Color) -> El {
    el().key(key.to_owned())
        .role("button")
        .label(title.to_owned())
        .focusable(true)
        .h(46.)
        .px(12.)
        .center()
        .radius(10.)
        .fill(bg)
        .child(label(title, 14., 600., fg).single_line().ellipsis("…").shrink())
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let tr = |pl: &'static str, en: &'static str| if s.en { en } else { pl };
    let color = |light, dark| Color::srgb(if cx.system_dark() { dark } else { light });
    let bg = color(0xfaf9f5, 0x171613);
    let surface = color(0xffffff, 0x232420);
    let ink = color(0x20211e, 0xf3f0e8);
    let muted = color(0x55564e, 0xb9b5aa);
    let line = color(0xd5d4cb, 0x45443d);
    let ember = color(0xb63f12, 0xff8553);
    let on = color(0xffffff, 0x1a0d06);
    let soft = color(0xfbe9e0, 0x3a2218);
    let narrow = cx.window_size().0 < 440.;
    let pad = if narrow { 16. } else { 28. };
    let section = |name| label(name, 14., 650., ink);
    let note = |t| label(t, 13., 400., muted).w_full().wrap();
    let choice = |key: &str, t: &str, active: bool| {
        button(key, t, if active { ember } else { ink }, if active { soft } else { surface })
            .border(1., if active { ember } else { line })
    };
    let header = row()
        .w_full()
        .items_center()
        .gap(8.)
        .child(icon(&LOGO, 36.))
        .child(label("Watra", 24., 700., ink))
        .child(label("Flash", 24., 400., muted))
        .child(el().grow(1.))
        .child(
            button("language", tr("EN", "PL"), muted, surface)
                .w(46.)
                .border(1., line)
                .on_press(|s: &mut State| s.en = !s.en),
        );
    let mut body = col().key("scroll").w_full().grow(1.).shrink().gap(10.).scroll(ScrollSpec { stick_bottom: false });
    let input = |i: usize, title: &str| {
        let style = TextStyle::new(15., 400.);
        let height = 46.;
        let inset = (height - style.line_px()) / 2.;
        text_input(&s.fields[i], style)
            .single_line()
            .shrink_by(0.)
            .key(format!("field-{i}"))
            .label(title.to_owned())
            .w_full()
            .h(height)
            .py(inset)
            .px(12.)
            .radius(9.)
            .fill(surface)
            .border(1., line)
            .color(ink)
            .on_edit(move |s: &mut State| &mut s.fields[i])
    };
    let group = || if narrow { col().w_full().gap(6.) } else { row().w_full().gap(8.) };
    let mut ways = group();
    for (network, key, title) in
        [(false, "usb", tr("Kabel USB", "USB cable")), (true, "network", tr("Sieć lokalna", "Local network"))]
    {
        ways = ways.child(choice(key, title, s.network == network).grow(1.).on_press(move |s: &mut State| {
            if s.network != network {
                s.network = network;
                s.file = None;
                s.status.clear()
            }
        }));
    }
    body = body.child(section(tr("Połączenie", "Connection"))).child(ways);
    if s.network {
        let title = tr("Adres płytki", "Board address");
        body = body.child(section(title).pt(8.)).child(input(5, title)).child(note(tr(
            "Na przykład 192.168.1.20 • płytka musi być sparowana z tym komputerem",
            "For example 192.168.1.20 • the board must be paired with this computer",
        )));
    } else {
        body = body.child(section(tr("Płytka", "Board")).pt(8.));
        if s.ports.is_empty() {
            body = body.child(
                col()
                    .w_full()
                    .padding(16.)
                    .radius(12.)
                    .fill(surface)
                    .border(1., line)
                    .gap(5.)
                    .child(label(
                        if s.scan_error {
                            tr("Błąd USB", "USB error")
                        } else {
                            tr("Czekam na płytkę", "Waiting for a board")
                        },
                        16.,
                        600.,
                        ink,
                    ))
                    .child(note(tr(
                        "Podłącz płytkę kablem USB do transmisji danych.",
                        "Connect your board with a USB data cable.",
                    ))),
            );
        }
        for p in &s.ports {
            let selected = s.selected.as_ref() == Some(p);
            let port = p.clone();
            body = body.child(choice(&p.name, &p.name, selected).w_full().on_press(move |s: &mut State| {
                s.selected = Some(port.clone());
                s.status.clear()
            }));
        }
        let mut models = group();
        for (id, model) in boards() {
            models = models.child(choice(id, model, s.board == Some(id)).grow(1.).on_press(move |s: &mut State| {
                s.board = Some(id);
                s.status.clear()
            }));
        }
        body = body.child(section(tr("Model płytki", "Board model")).pt(8.)).child(models);
    }
    let mut modes = group();
    for (update, key, title) in
        [(false, "full", tr("Pełna instalacja", "Full install")), (true, "update", tr("Aktualizacja", "Update"))]
    {
        modes = modes.child(choice(key, title, s.update == update).grow(1.).on_press(move |s: &mut State| {
            if s.update != update {
                s.update = update;
                s.file = None;
                s.status.clear()
            }
        }));
    }
    body = body.child(section(tr("Oprogramowanie", "Firmware")).pt(8.));
    if !s.network {
        body = body.child(modes);
    }
    body = body.child(note(if s.updates() {
        tr("Podpisany plik .watra • z możliwością powrotu", "Signed .watra release with rollback")
    } else {
        tr(
            "Zaufany plik ELF • nadpisuje system i zachowuje ustawienia",
            "Trusted ELF file • replaces firmware and keeps settings",
        )
    }));
    let name = s
        .file
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| tr("Wybierz plik…", "Choose file…").into());
    body = body.child(choice("file", &name, false).w_full().on_press(|_: &mut State, tx: &mut Tx| {
        tx.open_file(FileDialogOptions::default(), |s: &mut State, r, _| match r {
            Ok(Some(p)) => {
                s.file = Some(p);
                s.status.clear()
            }
            Ok(None) => (),
            Err(_) => s.status = "file".into(),
        })
    }));
    if !s.network {
        body = body.child(
            button(
                "advanced",
                if s.advanced {
                    tr("−  Ukryj i pomiń ustawienia", "−  Hide and skip settings")
                } else {
                    tr("+  Opcje zaawansowane", "+  Advanced options")
                },
                ember,
                bg,
            )
            .w_full()
            .on_press(|s: &mut State| {
                s.advanced = !s.advanced;
                s.status.clear()
            }),
        );
        if s.advanced {
            body = body.child(note(tr(
                "Puste pola pozostawią ustawienia bez zmian.",
                "Leave fields empty to keep current settings.",
            )));
            for (i, title) in [
                tr("Nazwa urządzenia", "Device name"),
                tr("Nazwa sieci Wi-Fi", "Wi-Fi network name"),
                tr("Hasło Wi-Fi", "Wi-Fi password"),
                tr("PIN panelu", "Panel PIN"),
                tr("Hasło Bluetooth", "Bluetooth password"),
            ]
            .into_iter()
            .enumerate()
            {
                body = body.child(section(title)).child(input(i, title));
            }
        }
    }
    let mut page = col().w_full().h_full().padding(pad).gap(16.).fill(bg).child(header);
    if s.busy {
        return page.child(
            col()
                .w_full()
                .grow(1.)
                .center()
                .gap(16.)
                .child(icon(&LOGO, 64.))
                .child(section(message(&s.status, s.en)).wrap().w_full())
                .child(if let Some(p) = s.percent { label(format!("{p}%"), 24., 650., ember) } else { el() })
                .child(note(if s.network {
                    tr("Nie wyłączaj płytki.", "Keep the board powered.")
                } else {
                    tr("Nie odłączaj kabla USB.", "Keep the USB cable connected.")
                })),
        );
    }
    page = page.child(body);
    if !s.status.is_empty() {
        page = page.child(
            label(
                message(&s.status, s.en),
                14.,
                550.,
                if s.status == "ok" { color(0x1f7a44, 0x5cc98a) } else { ember },
            )
            .w_full()
            .wrap()
            .role("status"),
        );
    }
    page.child(if s.job().is_some() {
        button("flash", "Flash", on, ember).w_full().on_press(State::start)
    } else {
        button("flash", "Flash", muted, line).w_full().focusable(false)
    })
}

fn main() {
    let mut spec = AppSpec::new("Watra Flash", (520., 640.), State::new, view);
    // On macOS the icon belongs to the application bundle.
    if !cfg!(target_os = "macos") {
        let _ = rune::set_app_icon(include_bytes!("../icon.png").as_slice());
    }
    spec.min_size = Some((320., 440.));
    let app = App::new(spec);
    let handle = app.handle();
    app.on_ready(move |_| {
        let h = handle.clone();
        handle.update(move |s, _| s.handle = Some(h));
        let handle = handle.clone();
        thread::spawn(move || {
            loop {
                let found = ports();
                handle.update_if(move |s, _| s.scan(found));
                thread::sleep(Duration::from_secs(1));
            }
        });
    })
    .on_close_request(|s, _| if s.busy { CloseResponse::Defer } else { CloseResponse::Close })
    .on_quit_request(|s, _| if s.busy { QuitResponse::Defer } else { QuitResponse::Quit })
    .run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn narrow_window_can_switch_languages_and_modes() {
        for dark in [false, true] {
            let mut rt = Runtime::new(State::new(), view, (320., 900.), Env { system_dark: dark, scale: 1. });
            for key in ["language", "network", "usb", "update", "advanced"] {
                rt.frame(0.);
                let (x, y) = rt.find(key).unwrap();
                assert!((0.0..320.).contains(&x) && (0.0..900.).contains(&y));
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
            }
            rt.frame(0.);
            assert!(rt.state.en && rt.state.update && rt.state.advanced);
        }
    }

    #[test]
    fn address_text_is_vertically_centered() {
        for en in [false, true] {
            for dark in [false, true] {
                let render = |address: &str| {
                    let mut state = State { network: true, en, ..State::new() };
                    state.fields[5].text = address.into();
                    let mut rt = Runtime::new(state, view, (320., 900.), Env { system_dark: dark, scale: 1. });
                    rt.frame(0.);
                    rt.capture_subtree_pixels("field-5").unwrap()
                };
                let empty = render("").with_rgba(|_, _, p| p.to_vec()).unwrap();
                render("192.168.1.20")
                    .with_rgba(|w, h, pixels| {
                        let stride = w as usize * 4;
                        let mut rows = pixels
                            .chunks_exact(stride)
                            .zip(empty.chunks_exact(stride))
                            .enumerate()
                            .filter_map(|(y, (filled, blank))| (filled != blank).then_some(y));
                        let top = rows.next().unwrap();
                        let bottom = h as usize - 1 - rows.next_back().unwrap();
                        assert!(top.abs_diff(bottom) <= 4, "top {top}, bottom {bottom}");
                    })
                    .unwrap();
            }
        }
    }

    #[test]
    fn over_the_network_an_address_and_a_file_are_enough() {
        let mut state = State { network: true, file: Some("new.watra".into()), ..State::new() };
        assert!(state.updates() && state.job().is_none());
        state.fields[5].text = "192.168.1.20".into();
        assert!(matches!(state.job(), Some(Job::Network { address, .. }) if address == "192.168.1.20"));
        state.network = false;
        assert!(state.job().is_none());
    }

    #[test]
    fn a_replacement_device_on_the_same_port_needs_a_new_selection() {
        let port = |id: &str| Port {
            name: "USB".into(),
            info: serialport::UsbPortInfo {
                vid: 0x303a,
                pid: 0x1001,
                serial_number: Some(id.into()),
                manufacturer: None,
                product: None,
            },
        };
        let mut state = State::new();
        state.scan(Ok(vec![port("first")]));
        state.selected = Some(port("first"));
        state.scan(Ok(vec![port("next")]));
        assert!(state.selected.is_none());
    }
}
