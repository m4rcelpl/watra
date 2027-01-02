//! Lays out one screen as lines of text. The colours are readable on a light and on a dark background.

use std::cmp::Ordering;

const PLAIN: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const MUTED: &str = "\x1b[38;5;244m";
const EMBER: &str = "\x1b[38;5;202m";
const EMBER_BOLD: &str = "\x1b[1;38;5;202m";
const GREEN: &str = "\x1b[38;5;35m";
/// Longer lines are hard to read.
const WIDEST: usize = 72;
// Windows has no better one in its console font.
const CHECK: &str = if cfg!(windows) { "√" } else { "✓" };

pub struct Page {
    width: usize,
    head: Vec<String>,
    body: Vec<String>,
    foot: Vec<String>,
    /// The line that must stay visible in a low window.
    focus: usize,
}

/// Shortens a text to the width. Names of files may hold codes that control the terminal, so those go out.
fn clip(text: &str, width: usize) -> String {
    let text: String = text.chars().map(|c| if c.is_control() { '?' } else { c }).collect();
    if text.chars().count() <= width {
        return text;
    }
    text.chars().take(width.saturating_sub(1)).chain(['…']).collect()
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let word = clip(word, width);
        match lines.last_mut() {
            Some(line) if line.is_empty() => line.push_str(&word),
            Some(line) if line.chars().count() + 1 + word.chars().count() <= width => {
                line.push(' ');
                line.push_str(&word);
            }
            _ => lines.push(word),
        }
    }
    lines
}

impl Page {
    pub fn new(columns: usize) -> Self {
        // Two columns on the left, and one free on the right, where some terminals would break the line.
        let width = columns.saturating_sub(4).clamp(20, WIDEST);
        Page { width, head: Vec::new(), body: Vec::new(), foot: Vec::new(), focus: 0 }
    }

    fn lines(&mut self, style: &str, text: &str) {
        for line in wrap(text, self.width) {
            self.body.push(format!("{style}{line}{PLAIN}"));
        }
    }

    pub fn header(&mut self, right: &str) {
        let space = self.width.saturating_sub("Watra Flash".len() + right.chars().count());
        self.head = vec![
            String::new(),
            format!("{EMBER_BOLD}Watra{PLAIN} {MUTED}Flash{}{right}{PLAIN}", " ".repeat(space)),
            format!("{MUTED}{}{PLAIN}", "─".repeat(self.width)),
            String::new(),
        ];
    }

    pub fn title(&mut self, text: &str) {
        self.lines(BOLD, text);
    }

    pub fn success(&mut self, text: &str) {
        self.lines(&format!("{BOLD}{GREEN}"), &format!("{CHECK} {text}"));
    }

    pub fn error(&mut self, text: &str) {
        self.lines(EMBER, &format!("! {text}"));
    }

    pub fn note(&mut self, text: &str) {
        self.lines(MUTED, text);
    }

    pub fn text(&mut self, text: &str) {
        self.lines("", text);
    }

    pub fn gap(&mut self) {
        self.body.push(String::new());
    }

    pub fn pair(&mut self, name: &str, value: &str) {
        let value = clip(value, self.width.saturating_sub(10));
        self.body.push(format!("{MUTED}{name:<10}{PLAIN}{value}"));
    }

    pub fn choice(&mut self, name: &str, about: &str, chosen: bool) {
        let (mark, style) = if chosen { ('›', EMBER_BOLD) } else { (' ', "") };
        if chosen {
            self.focus = self.body.len();
        }
        self.body.push(format!("{style}{mark} {}{PLAIN}", clip(name, self.width - 2)));
        for line in wrap(about, self.width - 2).iter().filter(|l| !l.is_empty()) {
            self.body.push(format!("{MUTED}  {line}{PLAIN}"));
        }
    }

    /// A field with its name, or a field alone.
    pub fn input(&mut self, name: &str, text: &str, chosen: bool) {
        let (mark, style) = if chosen { ('›', EMBER_BOLD) } else { (' ', "") };
        if chosen {
            self.focus = self.body.len();
        }
        let name = if name.is_empty() { String::new() } else { format!("{name:<20}") };
        // The end of a long text, because that is where the typing goes on.
        let room = self.width.saturating_sub(name.chars().count() + 4);
        let skip = text.chars().count().saturating_sub(room);
        let end: String = text.chars().skip(skip).collect();
        let cursor = if chosen { "█" } else { "" };
        self.body.push(format!("{style}{mark} {name}{PLAIN}{}{EMBER}{cursor}{PLAIN}", clip(&end, room)));
    }

    pub fn waiting(&mut self, text: &str, tick: usize) {
        self.lines("", &format!("{} {text}", if tick.is_multiple_of(2) { '●' } else { '•' }));
    }

    /// One part of the work: done, going on or still waiting.
    pub fn stage(&mut self, text: &str, order: Ordering, tick: usize) {
        match order {
            Ordering::Less => self.lines(GREEN, &format!("{CHECK} {text}")),
            Ordering::Equal => {
                self.focus = self.body.len();
                self.waiting(text, tick);
            }
            Ordering::Greater => self.lines(MUTED, &format!("○ {text}")),
        }
    }

    pub fn bar(&mut self, percent: usize) {
        let (percent, all) = (percent.min(100), self.width.saturating_sub(6).min(40));
        let full = all * percent / 100;
        self.body.push(format!(
            "{EMBER}{}{MUTED}{}{PLAIN} {BOLD}{percent:>3}%{PLAIN}",
            "█".repeat(full),
            "░".repeat(all - full)
        ));
    }

    /// What the keys do. Each one stays in one piece in a narrow window.
    pub fn footer(&mut self, keys: &[&str]) {
        let mut lines = vec![String::new()];
        for key in keys {
            match lines.last_mut() {
                Some(line) if line.is_empty() => line.push_str(key),
                Some(line) if line.chars().count() + 3 + key.chars().count() <= self.width => {
                    line.push_str(" · ");
                    line.push_str(key);
                }
                _ => lines.push(key.to_string()),
            }
        }
        self.foot = vec![String::new()];
        self.foot.extend(lines.iter().map(|line| format!("{MUTED}{line}{PLAIN}")));
    }

    /// The whole screen, written over the previous one.
    pub fn render(mut self, rows: usize) -> String {
        let room = rows.saturating_sub(self.head.len() + self.foot.len()).max(1);
        if self.body.len() > room {
            let first = self.focus.saturating_sub(room / 2).min(self.body.len() - room);
            self.body = self.body.split_off(first);
            self.body.truncate(room);
        }
        let lines: Vec<String> =
            self.head.iter().chain(&self.body).chain(&self.foot).take(rows).map(|l| format!("  {l}\x1b[K")).collect();
        format!("\x1b[H{}\x1b[J", lines.join("\r\n"))
    }
}
