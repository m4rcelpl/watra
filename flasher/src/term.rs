//! The terminal: single keys in, whole screens out.

use std::{
    io::{Error, ErrorKind, IsTerminal, Read, Write, stdin, stdout},
    sync::{Mutex, mpsc::Sender},
    thread,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Enter,
    Back,
    /// Deletes the last character.
    Erase,
    /// Deletes the whole text.
    Clear,
    Quit,
    Char(char),
}

/// Reads keys out of what the terminal sent and leaves an unfinished character for the next time.
pub fn keys(input: &mut Vec<u8>) -> Vec<Key> {
    let text = match std::str::from_utf8(input) {
        Ok(text) => text.to_string(),
        Err(e) if e.error_len().is_none() => String::from_utf8_lossy(&input[..e.valid_up_to()]).into_owned(),
        Err(_) => String::from_utf8_lossy(input).into_owned(),
    };
    let rest = std::str::from_utf8(input).err().filter(|e| e.error_len().is_none()).map(|e| e.valid_up_to());
    input.drain(..rest.unwrap_or(input.len()));

    let mut found = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        found.push(match c {
            '\x1b' if chars.next_if(|c| matches!(c, '[' | 'O')).is_some() => {
                // Numbers, and then the letter that says which key it was.
                let mut last = chars.next();
                while last.is_some_and(|c| !matches!(c, '@'..='~')) {
                    last = chars.next();
                }
                match last {
                    Some('A' | 'Z') => Key::Up,
                    Some('B') => Key::Down,
                    _ => continue,
                }
            }
            '\x1b' => Key::Back,
            '\r' | '\n' => Key::Enter,
            '\t' => Key::Down,
            '\x08' | '\x7f' => Key::Erase,
            '\x15' => Key::Clear,
            '\x03' => Key::Quit,
            c if c.is_control() => continue,
            c => Key::Char(c),
        });
    }
    found
}

#[cfg(unix)]
mod system {
    use std::{
        io::{Error, Result},
        process::{Command, Stdio},
    };

    pub type Saved = String;

    // Every Unix has this program, and without it we would need a library for the same few calls.
    fn stty(args: &[&str]) -> Result<String> {
        let out = Command::new("stty").args(args).stdin(Stdio::inherit()).output()?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            Err(Error::other("stty"))
        }
    }

    pub fn start() -> Result<Saved> {
        let saved = stty(&["-g"])?;
        stty(&["-icanon", "-echo", "-isig", "-ixon", "-icrnl", "min", "1", "time", "0"])?;
        Ok(saved)
    }

    pub fn restore(saved: &Saved) {
        let _ = stty(&[saved]);
    }

    pub fn size() -> Option<(usize, usize)> {
        let text = stty(&["size"]).ok()?;
        let (rows, columns) = text.split_once(' ')?;
        Some((columns.parse().ok()?, rows.parse().ok()?))
    }
}

#[cfg(windows)]
mod system {
    use crossterm_winapi::{ConsoleMode, Handle, ScreenBuffer};
    use std::io::Result;

    pub type Saved = (u32, u32);

    fn modes() -> Result<(ConsoleMode, ConsoleMode)> {
        Ok((Handle::current_in_handle()?.into(), Handle::current_out_handle()?.into()))
    }

    pub fn start() -> Result<Saved> {
        let (input, output) = modes()?;
        let saved = (input.mode()?, output.mode()?);
        // Keys come as on other systems. Selecting with the mouse is off, because it stops the program.
        input.set_mode(0x0200 | 0x0080)?;
        // Colours and moving the cursor.
        output.set_mode(saved.1 | 0x0001 | 0x0004).inspect_err(|_| restore(&saved))?;
        Ok(saved)
    }

    pub fn restore(saved: &Saved) {
        if let Ok((input, output)) = modes() {
            let _ = input.set_mode(saved.0);
            let _ = output.set_mode(saved.1);
        }
    }

    pub fn size() -> Option<(usize, usize)> {
        let size = ScreenBuffer::current().ok()?.info().ok()?.terminal_size();
        // The library gives the distance between the edges.
        Some((usize::try_from(size.width).ok()? + 1, usize::try_from(size.height).ok()? + 1))
    }
}

/// How the terminal was set before, as long as it is ours.
static SAVED: Mutex<Option<system::Saved>> = Mutex::new(None);

fn saved() -> std::sync::MutexGuard<'static, Option<system::Saved>> {
    SAVED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Columns and rows.
pub fn size() -> (usize, usize) {
    system::size().filter(|s| s.0 > 0 && s.1 > 0).unwrap_or((80, 24))
}

pub fn write(text: &str) {
    let mut out = stdout().lock();
    let _ = out.write_all(text.as_bytes()).and_then(|_| out.flush());
}

pub fn start() -> Result<(), Error> {
    if !stdin().is_terminal() || !stdout().is_terminal() {
        return Err(Error::other("no terminal"));
    }
    *saved() = Some(system::start()?);
    // The second screen, so that the earlier contents of the window come back at the end.
    write("\x1b[?1049h\x1b[?25l\x1b]0;Watra Flash\x07");
    Ok(())
}

/// Gives the terminal back as it was. Safe to call again.
pub fn restore() {
    if let Some(old) = saved().take() {
        write("\x1b[?25h\x1b[?1049l");
        system::restore(&old);
    }
}

/// Sends on everything that is typed.
pub fn listen<T: Send + 'static>(events: Sender<T>, event: impl Fn(Key) -> T + Send + 'static) {
    thread::spawn(move || {
        let (mut input, mut buf) = (Vec::new(), [0; 1024]);
        loop {
            let n = match stdin().lock().read(&mut buf) {
                // Windows gives nothing for Ctrl+Z and an error for half of a character. More keys will come.
                Ok(0) if cfg!(windows) => continue,
                Err(e) if cfg!(windows) && e.kind() == ErrorKind::InvalidData => continue,
                Ok(0) | Err(_) => return,
                Ok(n) => n,
            };
            input.extend(&buf[..n]);
            for key in keys(&mut input) {
                if events.send(event(key)).is_err() {
                    return;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_keys_and_waits_for_the_rest_of_a_letter() {
        let read = |bytes: &[u8]| keys(&mut bytes.to_vec());
        assert_eq!(read(b"\x1b[A\x1bOB\t\x1b[Z"), [Key::Up, Key::Down, Key::Down, Key::Up]);
        assert_eq!(read(b"\x1b"), [Key::Back]);
        assert_eq!(
            read(b"a\x7f\x08\x15\r\x03"),
            [Key::Char('a'), Key::Erase, Key::Erase, Key::Clear, Key::Enter, Key::Quit]
        );
        // Delete, F5 and an unfinished code are not letters.
        assert_eq!(read(b"\x1b[3~\x1b[15~\x00\x1b["), []);
        let mut input = "ż".as_bytes()[..1].to_vec();
        assert_eq!(keys(&mut input), []);
        input.extend(&"ż".as_bytes()[1..]);
        assert_eq!(keys(&mut input), [Key::Char('ż')]);
        assert!(input.is_empty());
        assert_eq!(read(&[0xff, b'a']).last(), Some(&Key::Char('a')));
    }
}
