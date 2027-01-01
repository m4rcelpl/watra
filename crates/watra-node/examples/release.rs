//! Puts a release together, for tools/release.sh.
//!
//! `release MODEL NUMBER IMAGE` prints what has to be signed. With the signature of that (a file, as
//! openssl writes it) as the last argument it prints the whole file, but only if devices will take it.
//! The image itself says what it was built for. Under another name it would drive the wrong pins.

use std::{env, error::Error, fs, io::Write};
use watra_node::release::{KEY, Release};

/// A text in the description that every image has near its beginning, see `esp_app_desc` in the firmware.
fn text(image: &[u8], at: usize) -> Option<&str> {
    let field = image.get(at..at + 32)?;
    std::str::from_utf8(field.split(|b| *b == 0).next()?).ok()
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [model, number, image, signature @ ..] = &args[..] else { return Err("see tools/release.sh".into()) };
    let image = fs::read(image)?;
    let (version, built_for) = (text(&image, 0x30), text(&image, 0x50));
    if version != Some(number) || built_for != Some(model) {
        return Err(format!("this image is {version:?} for {built_for:?}, not {number} for {model}").into());
    }
    let number = number.parse()?;
    let signed =
        Release::new(number, &image).and_then(|r| r.encode(model)).map_err(|_| "the image or the name is too long")?;
    let mut out = signed.to_vec();
    if let [flag, file] = signature
        && flag == "--verify"
    {
        let bytes = fs::read(file)?;
        let (head, payload) = bytes.split_first_chunk().ok_or("short release")?;
        let verified = Release::open(head, KEY, model, 0).map_err(|e| format!("invalid release: {e:?}"))?;
        if number != verified.number || image != payload || head.first_chunk() != Some(&signed) {
            return Err("release does not match the ELF".into());
        }
        return Ok(());
    }
    if let [signature] = signature {
        out.extend(p256::ecdsa::Signature::from_der(&fs::read(signature)?)?.to_bytes());
        let head = out[..].try_into()?;
        Release::open(&head, KEY, model, number - 1).map_err(|e| format!("no device would take this: {e:?}"))?;
        out.extend(image);
    }
    Ok(std::io::stdout().write_all(&out)?)
}
