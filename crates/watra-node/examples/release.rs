//! Puts a release together, for tools/release.sh.
//!
//! `release MODEL NUMBER IMAGE` prints what has to be signed. With the signature of that (a file, as
//! openssl writes it) as the last argument it prints the whole file, but only if devices will take it.

use std::{env, error::Error, fs, io::Write};
use watra_node::release::{KEY, Release};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [model, number, image, signature @ ..] = &args[..] else { return Err("see tools/release.sh".into()) };
    let (number, image) = (number.parse()?, fs::read(image)?);
    let signed =
        Release::new(number, &image).and_then(|r| r.encode(model)).map_err(|_| "the image or the name is too long")?;
    let mut out = signed.to_vec();
    if let [signature] = signature {
        out.extend(p256::ecdsa::Signature::from_der(&fs::read(signature)?)?.to_bytes());
        let head = out[..].try_into()?;
        Release::open(&head, KEY, model, number - 1).map_err(|e| format!("no device would take this: {e:?}"))?;
        out.extend(image);
    }
    Ok(std::io::stdout().write_all(&out)?)
}
