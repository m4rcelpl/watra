# Watra (beta)

**English** · [Polski](README.pl.md)

Control a light, pulse a gate relay or share one button with a neighbour. Watra runs on an ESP32-C6 and serves its own web panel over your home Wi-Fi. Once configured, it works without an account, internet access or a computer.

> [!IMPORTANT]
> **Watra is in beta.** Features, settings and the protocol can still change between releases, and some combinations are [not yet tested on hardware](docs/roadmap.md). Always keep another way to open a gate or door. Found a problem? [Open an issue](https://github.com/m4rcelpl/watra/issues), or [report a vulnerability privately](SECURITY.md).

[Install on a board](docs/guide.md) · [Security limits](docs/protocol.en.md#known-limits) · [Contribute](CONTRIBUTING.md)

## Try it without hardware

On macOS or Linux, install Rust with rustup and make sure `gzip` is available. From the repository root, run

```sh
rustup target add wasm32-unknown-unknown
cargo run --locked -p watra-sim -- /tmp/watra-demo.sock Demo
```

Open [the simulated controller](http://127.0.0.1:8480). Choose **Symulowana**, enter the test password `symulacja` and choose a disposable PIN. Use **EN** or **PL** in the header to change languages. Stop with Ctrl+C. Simulator settings last only for this run.

## Choose a setup

| To… | Start with |
| --- | --- |
| Install firmware on an ESP32-C6 or M5Stack NanoC6 | [USB installation and first setup](docs/guide.md#install-over-usb) |
| Control a relay or share access | [Buttons and revocable links](docs/guide.md#buttons-and-links) |
| Install firmware over USB, or update over USB or the local network, from a local file | [Watra Flash](flasher/) for Windows, Linux and macOS |
| Manage several boards from one computer | [Optional hub](docs/guide.md#desktop-hub) with USB, Wi-Fi and Bluetooth |
| Use one button in the Home app | [Apple Home](docs/apple-home.en.md) over Wi-Fi, uncertified |
| Reach the panel outside your home | [Cloudflare Tunnel](docs/tunnel.en.md), disabled by default |

**Security status.** Watra has no independent security audit. Commands use encrypted sessions, but the local panel page loads over HTTP. Use a trusted network.

## Inside the project

The [Rust firmware](firmware/) and [simulator](crates/watra-sim/) share the [controller logic](crates/watra-node/). The [hub](hub/) and controller serve the same [web interface](web/). The controller uses WebAssembly for the [Watra protocol](docs/protocol.en.md).

On macOS, run `tools/build-dist.sh` from the repository root. It builds **Watra Flash**, the `watra` hub and the Bluetooth helper in `dist/` without connecting to a board. For a full install in Watra Flash, choose the matching `dist/firmware/<board>.elf` file.

[Roadmap and hardware tests](docs/roadmap.md) · [Third-party notices](THIRD_PARTY.md) · [Commercial use](COMMERCIAL.md) · [Name and logo](TRADEMARKS.md)

Created by Marcel Garbarczyk (Babui). Code and examples use [BSD-3-Clause](LICENSE.md). Documentation uses [CC BY 4.0](DOCUMENTATION-LICENSE.md).
