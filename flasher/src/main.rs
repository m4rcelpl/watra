#![forbid(unsafe_code)]

use std::{
    path::PathBuf,
    sync::mpsc::{RecvTimeoutError, channel},
    thread,
    time::{Duration, Instant},
};
mod device;
mod image;
mod page;
mod rom;
mod term;
mod text;
use device::{Contents, Job, Port, ports};
use page::Page;
use term::Key;
use text::{message, step_name};
use watra_flash::flash::boards;

const RELEASES: &str = "github.com/m4rcelpl/watra/releases";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Task {
    Install,
    Update,
    Network,
}

/// One screen asks about one thing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Task,
    Port,
    Model,
    Address,
    File,
    /// Typing the path of a file that is not on the list.
    Path,
    Options,
    Fields,
    Summary,
    Work,
    End,
}

enum Event {
    Key(Key),
    Ports(Result<Vec<Port>, String>),
    Stage(&'static str, Option<usize>),
    Done(Result<(), String>),
}

enum Action {
    Quit,
    Start(Job),
}

struct App {
    en: bool,
    step: Step,
    cursor: usize,
    task: Task,
    /// None before the first look.
    ports: Option<Result<Vec<Port>, String>>,
    port: Option<Port>,
    /// How many times in a row the chosen board was not there.
    missed: usize,
    board: (&'static str, &'static str),
    address: String,
    /// Where to look for files.
    places: Vec<PathBuf>,
    files: Vec<(PathBuf, Contents)>,
    file: Option<(PathBuf, Contents)>,
    path: String,
    fields: [String; 5],
    error: Option<String>,
    stage: &'static str,
    percent: Option<usize>,
    /// Counts half seconds, for what moves while we wait.
    tick: usize,
}

impl App {
    fn new(en: bool, places: Vec<PathBuf>) -> Self {
        App {
            en,
            step: Step::Task,
            cursor: 0,
            task: Task::Install,
            ports: None,
            port: None,
            missed: 0,
            board: boards().next().unwrap_or_default(),
            address: String::new(),
            places,
            files: Vec::new(),
            file: None,
            path: String::new(),
            fields: Default::default(),
            error: None,
            stage: "check",
            percent: None,
            tick: 0,
        }
    }

    fn tr(&self, pl: &'static str, en: &'static str) -> &'static str {
        if self.en { en } else { pl }
    }

    fn go(&mut self, step: Step) {
        self.step = step;
        self.cursor = 0;
        self.error = None;
        if step == Step::File {
            let model = (self.task != Task::Network).then_some(self.board.1);
            self.files = device::files(&self.places, model, self.task != Task::Install);
        }
    }

    fn found(&self) -> &[Port] {
        self.ports.as_ref().and_then(|p| p.as_deref().ok()).unwrap_or_default()
    }

    /// The questions of this task, for the counter at the top.
    fn questions(&self) -> &'static [Step] {
        match self.task {
            Task::Network => &[Step::Address, Step::File, Step::Summary],
            _ => &[Step::Port, Step::Model, Step::File, Step::Options, Step::Summary],
        }
    }

    fn scanned(&mut self, found: Result<Vec<Port>, String>) {
        // The same board stays highlighted when others come and go.
        let highlighted = self.found().get(self.cursor).filter(|_| self.step == Step::Port).cloned();
        self.ports = Some(found);
        if self.step == Step::Port {
            self.cursor = self.found().iter().position(|p| Some(p) == highlighted.as_ref()).unwrap_or(0);
        }
        // A board without working firmware keeps restarting, and its port is gone for a moment each time.
        let here = self.port.as_ref().is_some_and(|p| self.found().contains(p));
        self.missed = if here { 0 } else { self.missed + 1 };
        let choosing =
            matches!(self.step, Step::Model | Step::File | Step::Path | Step::Options | Step::Fields | Step::Summary);
        if choosing && self.task != Task::Network && self.missed >= 3 {
            self.go(Step::Port);
            self.error = Some("unplugged".into());
        }
    }

    /// What can be chosen on this screen, with an explanation of each.
    fn choices(&self) -> Vec<(String, String)> {
        let tr = |pl, en| self.tr(pl, en);
        let list: &[(&str, &str)] = match self.step {
            Step::Task => &[
                (
                    tr("Zainstaluj Watrę na płytce", "Install Watra on a board"),
                    tr(
                        "Nowa płytka albo naprawa. Potrzebny kabel USB. Ustawienia zostają.",
                        "For a new board or a repair. Needs a USB cable. Settings stay.",
                    ),
                ),
                (
                    tr("Zaktualizuj przez kabel USB", "Update over a USB cable"),
                    tr("Płytka ma już Watrę.", "The board already runs Watra."),
                ),
                (
                    tr("Zaktualizuj przez sieć domową", "Update over the home network"),
                    tr(
                        "Płytka ma już Watrę i jest sparowana z tym komputerem.",
                        "The board already runs Watra and is paired with this computer.",
                    ),
                ),
                (tr("Zakończ", "Quit"), ""),
            ],
            Step::Port => {
                return self
                    .found()
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let (name, serial) = known_as(p);
                        (format!("{} {} ({name})", tr("Płytka", "Board"), i + 1), serial.to_string())
                    })
                    .collect();
            }
            Step::Model => return boards().map(|b| (b.1.to_string(), String::new())).collect(),
            Step::File => {
                let mut list: Vec<_> =
                    self.files.iter().map(|(path, contents)| self.describe(path, contents)).collect();
                list.push((
                    tr("Wskaż inny plik…", "Choose another file…").into(),
                    tr("Wystarczy przeciągnąć go do tego okna.", "You can drag it into this window.").into(),
                ));
                list.push((tr("Szukaj jeszcze raz", "Search again").into(), String::new()));
                return list;
            }
            Step::Options => &[
                (
                    tr("Przejdź dalej", "Continue"),
                    tr(
                        "Nic nie zmieniaj. Ustawienia zmienisz też później w panelu.",
                        "Change nothing. You can change settings later in the panel.",
                    ),
                ),
                (
                    tr("Ustaw teraz", "Set up now"),
                    tr("Nazwa, Wi-Fi, PIN i hasło Bluetooth.", "Name, Wi-Fi, PIN and Bluetooth password."),
                ),
            ],
            Step::Summary => &[
                (
                    if self.task == Task::Install { tr("Zainstaluj", "Install") } else { tr("Zaktualizuj", "Update") },
                    "",
                ),
                (tr("Wróć", "Go back"), ""),
            ],
            Step::End if self.error.is_none() => {
                &[(tr("Następna płytka", "Another board"), ""), (tr("Zakończ", "Quit"), "")]
            }
            Step::End => &[
                (tr("Spróbuj ponownie", "Try again"), ""),
                (tr("Zacznij od początku", "Start over"), ""),
                (tr("Zakończ", "Quit"), ""),
            ],
            Step::Address | Step::Path | Step::Fields | Step::Work => &[],
        };
        list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    fn describe(&self, path: &std::path::Path, contents: &Contents) -> (String, String) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let place = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
        // Windows adds this to a path that it has checked.
        let place = place.trim_start_matches(r"\\?\").to_string();
        match contents {
            Contents::Program => (name, place),
            Contents::Release(number, model) => {
                (format!("{} {number}, {model}", self.tr("Wydanie", "Release")), format!("{name}, {place}"))
            }
        }
    }

    fn rows(&self) -> usize {
        // The fields, and then the button under them.
        if self.step == Step::Fields { self.fields.len() + 1 } else { self.choices().len() }
    }

    /// The text that the keyboard writes to now.
    fn typed(&mut self) -> Option<&mut String> {
        match self.step {
            Step::Address => Some(&mut self.address),
            Step::Path => Some(&mut self.path),
            Step::Fields => self.fields.get_mut(self.cursor),
            _ => None,
        }
    }

    fn back(&mut self) -> Option<Action> {
        let network = self.task == Task::Network;
        let before = match self.step {
            Step::Task => return Some(Action::Quit),
            Step::Work => return None,
            Step::Port | Step::Address | Step::End => Step::Task,
            Step::Model => Step::Port,
            Step::File if network => Step::Address,
            Step::File => Step::Model,
            Step::Path | Step::Options => Step::File,
            Step::Summary if network => Step::File,
            Step::Fields | Step::Summary => Step::Options,
        };
        self.go(before);
        None
    }

    fn key(&mut self, key: Key) -> Option<Action> {
        if self.step == Step::Work {
            return None;
        }
        let rows = self.rows();
        if matches!(key, Key::Char(_) | Key::Erase | Key::Clear) && self.typed().is_some() {
            // It was about the text before the change.
            self.error = None;
        }
        match key {
            Key::Quit => return Some(Action::Quit),
            Key::Back => return self.back(),
            Key::Enter => return self.enter(),
            Key::Up if rows > 0 => self.cursor = (self.cursor + rows - 1) % rows,
            Key::Down if rows > 0 => self.cursor = (self.cursor + 1) % rows,
            Key::Up | Key::Down => (),
            Key::Char(c) => match self.typed() {
                Some(text) => text.push(c),
                None if c.eq_ignore_ascii_case(&'l') => self.en = !self.en,
                None => (),
            },
            Key::Erase => {
                if let Some(text) = self.typed() {
                    text.pop();
                }
            }
            Key::Clear => {
                if let Some(text) = self.typed() {
                    text.clear();
                }
            }
        }
        None
    }

    fn enter(&mut self) -> Option<Action> {
        let update = self.task != Task::Install;
        let chosen = if self.task == Task::Network { Step::Summary } else { Step::Options };
        match (self.step, self.cursor) {
            (Step::Task, 3) => return Some(Action::Quit),
            (Step::Task, i) => {
                self.task = [Task::Install, Task::Update, Task::Network][i];
                // From an earlier attempt, perhaps for another board.
                self.fields = Default::default();
                self.go(if i == 2 { Step::Address } else { Step::Port });
            }
            (Step::Port, i) => {
                if let Some(port) = self.found().get(i).cloned() {
                    self.port = Some(port);
                    self.missed = 0;
                    self.go(Step::Model);
                }
            }
            (Step::Model, i) => {
                self.board = boards().nth(i)?;
                self.go(Step::File);
            }
            (Step::Address, _) => {
                if self.address.trim().is_empty() {
                    self.error = Some("no_address".into());
                } else {
                    self.go(Step::File);
                }
            }
            (Step::File, i) => match self.files.get(i) {
                Some(file) => {
                    self.file = Some(file.clone());
                    self.go(chosen);
                }
                None => self.go(if i == self.files.len() { Step::Path } else { Step::File }),
            },
            (Step::Path, _) if self.path.trim().is_empty() => (),
            (Step::Path, _) => {
                let path = dropped(&self.path);
                let model = (self.task != Task::Network).then_some(self.board.1);
                match device::inspect(&path, model, update) {
                    Ok(contents) => {
                        self.file = Some((path, contents));
                        self.path.clear();
                        self.go(chosen);
                    }
                    Err(e) => self.error = Some(e),
                }
            }
            (Step::Options, 0) => {
                self.fields = Default::default();
                self.go(Step::Summary);
            }
            (Step::Options, _) => self.go(Step::Fields),
            (Step::Fields, i) if i < self.fields.len() => self.cursor += 1,
            (Step::Fields, _) => match device::check(&self.fields) {
                Ok(()) => self.go(Step::Summary),
                Err(e) => self.error = Some(e.into()),
            },
            (Step::Summary, 0) => return self.start(),
            (Step::Summary, _) => return self.back(),
            (Step::End, i) => match (i, self.error.is_some()) {
                (0, true) => return self.start(),
                (0, false) | (1, true) => self.go(Step::Task),
                _ => return Some(Action::Quit),
            },
            (Step::Work, _) => (),
        }
        None
    }

    fn start(&mut self) -> Option<Action> {
        let (file, _) = self.file.clone()?;
        let job = if self.task == Task::Network {
            Job::Network { address: self.address.trim().into(), file }
        } else {
            Job::Usb {
                port: Box::new(self.port.clone()?),
                board: self.board.0,
                file,
                update: self.task == Task::Update,
                fields: self.fields.clone(),
            }
        };
        self.go(Step::Work);
        (self.stage, self.percent) = ("check", None);
        Some(Action::Start(job))
    }

    fn done(&mut self, result: Result<(), String>) {
        self.go(Step::End);
        self.error = result.err();
        if self.error.is_none() {
            self.fields = Default::default();
        }
    }

    fn view(&self, width: usize) -> Page {
        let tr = |pl, en| self.tr(pl, en);
        let mut page = Page::new(width);
        let asked = match self.step {
            Step::Path => Step::File,
            Step::Fields => Step::Options,
            step => step,
        };
        let questions = self.questions();
        page.header(&match questions.iter().position(|s| *s == asked) {
            Some(i) if self.step != Step::Task => {
                format!("{} {} {} {}", tr("Krok", "Step"), i + 1, tr("z", "of"), questions.len())
            }
            _ => String::new(),
        });
        match self.step {
            Step::Task => page.title(tr("Co chcesz zrobić?", "What would you like to do?")),
            Step::Port => match &self.ports {
                Some(Err(_)) => {
                    page.title(tr("Nie mogę sprawdzić portów USB", "Cannot check the USB ports"));
                    page.note(tr(
                        "Podłącz płytkę jeszcze raz. Próbuję dalej sam.",
                        "Plug the board in again. I keep trying.",
                    ));
                }
                _ if self.found().is_empty() => {
                    page.title(tr("Podłącz płytkę kablem USB", "Connect the board with a USB cable"));
                    page.note(tr(
                        "Użyj kabla do przesyłania danych. Kabel tylko do ładowania nie zadziała.",
                        "Use a data cable. A cable made only for charging will not work.",
                    ));
                    page.gap();
                    page.waiting(tr("Czekam na płytkę…", "Waiting for the board…"), self.tick);
                }
                _ => {
                    page.title(tr("Którą płytkę wybierasz?", "Which board is it?"));
                    page.note(tr(
                        "Jeśli nie wiesz, odłącz pozostałe płytki.",
                        "If you are not sure, disconnect the other boards.",
                    ));
                }
            },
            Step::Model => {
                page.title(tr("Jaki to model?", "Which model is it?"));
                page.note(tr(
                    "Nazwa jest na płytce albo na obudowie. Program nie rozpozna jej sam.",
                    "The name is on the board or its case. The program cannot detect it.",
                ));
            }
            Step::Address => {
                page.title(tr("Jaki adres ma płytka?", "What is the address of the board?"));
                page.note(tr(
                    "To ten sam adres, pod którym otwierasz jej panel w przeglądarce, na przykład 192.168.1.20.",
                    "The same address that opens its panel in the browser, for example 192.168.1.20.",
                ));
                page.gap();
                page.input("", &self.address, true);
            }
            Step::File => {
                page.title(tr("Wybierz plik z systemem", "Choose the firmware file"));
                if self.files.is_empty() {
                    page.note(tr(
                        "Nie ma pasującego pliku w folderze Pobrane ani obok tego programu. Pobierz go ze strony:",
                        "There is no matching file in Downloads or next to this program. Download it from:",
                    ));
                    page.text(RELEASES);
                }
                let model = if self.task == Task::Network { "" } else { self.board.1 };
                let kind = if self.task == Task::Install { ".elf" } else { ".watra" };
                page.note(&format!("{} {kind} {model}", tr("Potrzebny plik:", "File needed:")));
            }
            Step::Path => {
                page.title(tr("Przeciągnij plik do tego okna", "Drag the file into this window"));
                page.note(tr(
                    "Możesz też wpisać jego ścieżkę. Potem naciśnij Enter.",
                    "You can also type its path. Then press Enter.",
                ));
                page.gap();
                page.input("", &self.path, true);
            }
            Step::Options => page.title(tr("Ustawić coś od razu?", "Set anything up now?")),
            Step::Fields => {
                page.title(tr("Ustawienia płytki", "Board settings"));
                page.note(tr(
                    "Wypełnij to, co chcesz zmienić. Puste pole niczego nie zmienia.",
                    "Fill in what you want to change. An empty field changes nothing.",
                ));
                page.gap();
                for (i, text) in self.fields.iter().enumerate() {
                    let shown = if i < 2 { text.clone() } else { "•".repeat(text.chars().count()) };
                    page.input(self.field_name(i), &shown, self.cursor == i);
                }
                page.gap();
                page.choice(tr("Dalej", "Continue"), "", self.cursor == self.fields.len());
            }
            Step::Summary => {
                page.title(tr("Wszystko się zgadza?", "Is everything right?"));
                if self.task == Task::Network {
                    page.pair(tr("Adres", "Address"), &self.address);
                } else {
                    if let Some(port) = &self.port {
                        let (name, serial) = known_as(port);
                        page.pair(tr("Płytka", "Board"), &format!("{name} {serial}"));
                    }
                    page.pair("Model", self.board.1);
                }
                if let Some((path, contents)) = &self.file {
                    page.pair(tr("Plik", "File"), &self.describe(path, contents).0);
                }
                let set: Vec<_> = (0..5).filter(|i| !self.fields[*i].is_empty()).map(|i| self.field_name(i)).collect();
                if !set.is_empty() {
                    page.pair(tr("Zmiany", "Changes"), &set.join(", "));
                }
                page.gap();
                page.note(tr(
                    "Jeśli na tym komputerze działa Hub Watra, najpierw go zatrzymaj.",
                    "If the Watra hub is running on this computer, stop it first.",
                ));
                page.note(if self.task == Task::Network {
                    tr("Nie wyłączaj płytki do końca pracy.", "Keep the board powered until the end.")
                } else {
                    tr("Nie odłączaj kabla do końca pracy.", "Keep the cable connected until the end.")
                });
            }
            Step::Work => {
                page.title(if self.task == Task::Install {
                    tr("Instaluję Watrę", "Installing Watra")
                } else {
                    tr("Aktualizuję płytkę", "Updating the board")
                });
                page.note(if self.task == Task::Network {
                    tr("Nie wyłączaj płytki.", "Keep the board powered.")
                } else {
                    tr("Nie odłączaj kabla USB.", "Keep the USB cable connected.")
                });
                page.gap();
                let stages: &[&str] = match self.task {
                    Task::Install => &["check", "write", "verify", "boot", "setup"],
                    Task::Update => &["check", "boot", "update", "trial", "setup"],
                    Task::Network => &["check", "connect", "update", "trial"],
                };
                let now = stages.iter().position(|s| *s == self.stage).unwrap_or(0);
                for (i, stage) in stages.iter().enumerate() {
                    page.stage(step_name(stage, self.en), i.cmp(&now), self.tick);
                }
                page.gap();
                if let Some(percent) = self.percent {
                    page.bar(percent);
                }
            }
            Step::End if self.error.is_none() => {
                page.success(tr("Gotowe. Płytka działa.", "Done. The board is running."));
                if self.task != Task::Network {
                    page.note(tr("Możesz odłączyć kabel.", "You can disconnect the cable."));
                }
            }
            Step::End => page.title(match self.error.as_deref() {
                Some("failed_setup" | "wifi") => tr("Prawie gotowe", "Almost done"),
                _ => tr("Nie udało się", "That did not work"),
            }),
        }
        if let Some(error) = &self.error {
            page.gap();
            page.error(message(error, self.en));
        }
        let choices = self.choices();
        if !choices.is_empty() {
            page.gap();
        }
        for (i, (name, about)) in choices.iter().enumerate() {
            page.choice(name, about, i == self.cursor);
        }
        let mut hints = Vec::new();
        if self.step != Step::Work {
            if self.rows() > 1 {
                hints.push(tr("↑↓ wybór", "↑↓ select"));
            }
            if self.rows() > 0 || matches!(self.step, Step::Address | Step::Path) {
                hints.push(tr("Enter dalej", "Enter continue"));
            }
            hints.push(if self.step == Step::Task {
                tr("Esc koniec", "Esc quit")
            } else {
                tr("Esc wstecz", "Esc back")
            });
            if !matches!(self.step, Step::Address | Step::Path | Step::Fields) {
                hints.push(tr("L English", "L Polski"));
            }
        }
        page.footer(&hints);
        page
    }

    fn field_name(&self, i: usize) -> &'static str {
        match i {
            0 => self.tr("Nazwa urządzenia", "Device name"),
            1 => self.tr("Nazwa sieci Wi-Fi", "Wi-Fi network name"),
            2 => self.tr("Hasło Wi-Fi", "Wi-Fi password"),
            3 => self.tr("PIN panelu", "Panel PIN"),
            _ => self.tr("Hasło Bluetooth", "Bluetooth password"),
        }
    }
}

/// How the system calls the port, and the number of the board itself.
fn known_as(port: &Port) -> (&str, &str) {
    (port.name.trim_start_matches("/dev/"), port.info.serial_number.as_deref().unwrap_or_default())
}

/// A path as the terminal writes it when somebody drops a file on the window.
fn dropped(text: &str) -> PathBuf {
    let text = text.trim();
    for quote in ['"', '\''] {
        if let Some(inside) = text.strip_prefix(quote).and_then(|t| t.strip_suffix(quote)) {
            return inside.into();
        }
    }
    if cfg!(windows) {
        return text.into();
    }
    let mut path = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        path.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    match (path.strip_prefix("~/"), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => path.into(),
    }
}

/// Polish unless the system clearly speaks something else. Windows does not say it here.
fn english() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|v| !v.is_empty())
        .is_some_and(|v| !v.starts_with("pl"))
}

fn places() -> Vec<PathBuf> {
    let program = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_path_buf()));
    let downloads = std::env::home_dir().map(|home| home.join("Downloads"));
    [std::env::current_dir().ok(), program, downloads].into_iter().flatten().collect()
}

fn main() {
    let en = english();
    if term::start().is_err() {
        eprintln!("{}", if en { "Open Watra Flash in a terminal." } else { "Uruchom Watra Flash w terminalu." });
        std::process::exit(1);
    }
    // A mistake of ours must not leave the person with a broken terminal.
    std::panic::set_hook(Box::new(move |what| {
        term::restore();
        eprintln!("{}\n{what}", message("failure", en));
    }));
    let (events, inbox) = channel();
    term::listen(events.clone(), Event::Key);
    let scanner = events.clone();
    thread::spawn(move || {
        while scanner.send(Event::Ports(ports())).is_ok() {
            thread::sleep(Duration::from_secs(1));
        }
    });

    let mut app = App::new(en, places());
    let (mut size, mut measured, mut shown) = (term::size(), Instant::now(), String::new());
    let start = Instant::now();
    loop {
        app.tick = (start.elapsed().as_millis() / 500) as usize;
        let frame = app.view(size.0).render(size.1);
        if frame != shown {
            term::write(&frame);
            shown = frame;
        }
        let action = match inbox.recv_timeout(Duration::from_millis(250)) {
            Ok(Event::Key(key)) => app.key(key),
            Ok(Event::Ports(found)) => {
                app.scanned(found);
                None
            }
            Ok(Event::Stage(stage, percent)) => {
                (app.stage, app.percent) = (stage, percent);
                None
            }
            Ok(Event::Done(result)) => {
                app.done(result);
                None
            }
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(Action::Quit),
        };
        match action {
            Some(Action::Quit) => break,
            Some(Action::Start(job)) => {
                let events = events.clone();
                thread::spawn(move || {
                    let result = job.run(|stage, percent| {
                        let _ = events.send(Event::Stage(stage, percent));
                    });
                    let _ = events.send(Event::Done(result));
                });
            }
            None => (),
        }
        if measured.elapsed() > Duration::from_secs(1) {
            let now = term::size();
            // The terminal may have moved the old text around.
            if now != size {
                term::write("\x1b[2J");
                shown.clear();
            }
            (size, measured) = (now, Instant::now());
        }
    }
    term::restore();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(id: &str) -> Port {
        let info = serialport::UsbPortInfo {
            vid: 0x303a,
            pid: 0x1001,
            serial_number: Some(id.into()),
            manufacturer: None,
            product: None,
        };
        Port { name: "/dev/cu.usb".into(), info }
    }

    fn app() -> App {
        App::new(false, Vec::new())
    }

    fn press(app: &mut App, keys: &[Key]) -> Option<Action> {
        keys.iter().filter_map(|k| app.key(*k)).last()
    }

    fn plain(app: &App, width: usize) -> String {
        let mut out = String::new();
        let screen = app.view(width).render(1000);
        let mut chars = screen.chars();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                chars.find(|c| c.is_ascii_alphabetic());
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn the_first_enter_on_every_screen_leads_to_the_installation() {
        let mut app = app();
        press(&mut app, &[Key::Enter]);
        // Nothing to choose before a board appears.
        press(&mut app, &[Key::Enter]);
        assert_eq!(app.step, Step::Port);
        app.scanned(Ok(vec![port("first")]));
        press(&mut app, &[Key::Enter, Key::Enter]);
        assert_eq!(app.step, Step::File);
        app.files = vec![("new.elf".into(), Contents::Program)];
        press(&mut app, &[Key::Enter, Key::Enter]);
        assert_eq!(app.step, Step::Summary);
        let Some(Action::Start(Job::Usb { update: false, board, .. })) = press(&mut app, &[Key::Enter]) else {
            panic!("no work")
        };
        assert_eq!(board, boards().next().unwrap().0);

        // Nothing stops the work, and then the same can be repeated.
        assert!(press(&mut app, &[Key::Quit, Key::Back, Key::Enter]).is_none());
        app.scanned(Ok(Vec::new()));
        assert_eq!(app.step, Step::Work);
        app.done(Err("failed_write".into()));
        assert!(matches!(press(&mut app, &[Key::Enter]), Some(Action::Start(_))));
        app.done(Ok(()));
        press(&mut app, &[Key::Enter]);
        assert_eq!(app.step, Step::Task);
    }

    #[test]
    fn over_the_network_an_address_and_a_file_are_enough() {
        let mut app = app();
        press(&mut app, &[Key::Down, Key::Down, Key::Enter, Key::Enter]);
        assert_eq!((app.step, app.error.as_deref()), (Step::Address, Some("no_address")));
        press(&mut app, &"192.168.1.20".chars().map(Key::Char).collect::<Vec<_>>());
        press(&mut app, &[Key::Enter]);
        app.files = vec![("new.watra".into(), Contents::Release(12, "ESP32-C6"))];
        press(&mut app, &[Key::Enter]);
        // No board on the cable is needed.
        app.scanned(Ok(Vec::new()));
        let Some(Action::Start(Job::Network { address, .. })) = press(&mut app, &[Key::Enter]) else {
            panic!("no work")
        };
        assert_eq!(address, "192.168.1.20");
    }

    #[test]
    fn a_replacement_device_on_the_same_port_needs_a_new_selection() {
        let mut app = app();
        press(&mut app, &[Key::Enter]);
        app.scanned(Ok(vec![port("first")]));
        press(&mut app, &[Key::Enter]);
        app.scanned(Ok(vec![port("first"), port("second")]));
        assert_eq!(app.step, Step::Model);
        // A moment without the board changes nothing, as when it restarts.
        for found in [Ok(vec![port("next")]), Err("scan".into()), Ok(vec![port("first")]), Ok(Vec::new())] {
            app.scanned(found);
            assert_eq!(app.step, Step::Model);
        }
        app.scanned(Ok(vec![port("next")]));
        app.scanned(Ok(vec![port("next")]));
        assert_eq!((app.step, app.error.as_deref()), (Step::Port, Some("unplugged")));
    }

    #[test]
    fn the_highlight_follows_the_board_and_not_its_place() {
        let mut app = app();
        press(&mut app, &[Key::Enter]);
        app.scanned(Ok(vec![port("first"), port("second")]));
        press(&mut app, &[Key::Down]);
        app.scanned(Ok(vec![port("new"), port("first"), port("second")]));
        assert_eq!(app.cursor, 2);
        app.scanned(Ok(vec![port("second")]));
        press(&mut app, &[Key::Enter]);
        assert!(app.port == Some(port("second")));
        app.go(Step::Summary);
        assert!(plain(&app, 80).contains("second"));
    }

    #[test]
    fn letters_go_to_the_field_and_secrets_stay_hidden() {
        let mut app = app();
        app.scanned(Ok(vec![port("first")]));
        app.port = Some(port("first"));
        app.go(Step::Fields);
        press(&mut app, &[Key::Char('l'), Key::Enter, Key::Char('S'), Key::Enter, Key::Char('q'), Key::Char('7')]);
        assert_eq!(app.fields[..3], ["l", "S", "q7"]);
        assert!(!app.en);
        let screen = plain(&app, 80);
        assert!(screen.contains("••") && !screen.contains("q7"));
        press(&mut app, &[Key::Down, Key::Down, Key::Down, Key::Enter]);
        assert_eq!((app.step, app.error.as_deref()), (Step::Fields, Some("settings")));
    }

    #[test]
    fn every_screen_fits_a_small_window_in_both_languages() {
        let mut app = app();
        app.scanned(Ok(vec![port("first")]));
        app.port = Some(port("first"));
        let long = PathBuf::from("/home/someone/Downloads").join("x\x1b[2J".repeat(40));
        app.file = Some((long.clone(), Contents::Program));
        for en in [false, true] {
            app.en = en;
            for task in [Task::Install, Task::Update, Task::Network] {
                app.task = task;
                for step in [
                    Step::Task,
                    Step::Port,
                    Step::Model,
                    Step::Address,
                    Step::File,
                    Step::Path,
                    Step::Options,
                    Step::Fields,
                    Step::Summary,
                    Step::Work,
                    Step::End,
                ] {
                    app.go(step);
                    app.files = vec![(long.clone(), Contents::Program); 5];
                    app.percent = Some(100);
                    for error in [None, Some("weak".to_string())] {
                        app.error = error;
                        for width in [40, 80, 200] {
                            for line in plain(&app, width).lines() {
                                assert!(line.chars().count() < width, "{step:?} {width}: {line}");
                            }
                        }
                        // The usual window shows everything at once, and a low one what is chosen.
                        assert!(app.view(80).render(24).matches('\n').count() < 24, "{step:?}");
                        app.cursor = app.rows().saturating_sub(1);
                        let low = app.view(80).render(12);
                        assert!(low.matches('\n').count() < 12);
                        assert!(app.rows() == 0 || low.contains('›'), "{step:?}");
                        // A name of a file must not control the terminal.
                        assert!(!low[1..].contains("\x1b[2J"));
                    }
                }
            }
        }
    }

    #[test]
    #[cfg(unix)]
    fn understands_a_dropped_file() {
        for text in [r"/a/My\ File.elf ", "'/a/My File.elf'", "\"/a/My File.elf\""] {
            assert_eq!(dropped(text), PathBuf::from("/a/My File.elf"));
        }
        assert_eq!(dropped("~/x.elf"), std::env::home_dir().unwrap().join("x.elf"));
    }
}
