# Third-party software and names

[LICENSE.md](LICENSE.md) covers the code in this repository. The parts below belong to others and keep their own licenses. Cargo downloads the Rust dependencies for the build. The source tree does not bundle the radio archives.

## Libraries

The table lists direct dependencies. Run `node tools/licenses.mjs` to print the name, version and declared license of every external package across the [workspace](Cargo.lock), [firmware](firmware/Cargo.lock), [browser](firmware/browser/Cargo.lock) and [Watra Flash](flasher/Cargo.lock) lockfiles. The inventory includes tools and targets that may be absent from an individual binary.

| Library | Where | License |
|---|---|---|
| `esp-hal`, `esp-radio`, `esp-rtos`, `esp-alloc`, `esp-bootloader-esp-idf` | firmware | MIT or Apache-2.0 |
| `x25519-dalek` | firmware, hub, panel | BSD-3-Clause |
| `ed25519-dalek` | Apple Home (firmware and simulator) | BSD-3-Clause |
| `chacha20poly1305`, `sha2`, `p256` | firmware, hub, panel and simulator | MIT or Apache-2.0 |
| `crypto-bigint` | Apple Home | MIT or Apache-2.0 |
| `p384` | firmware, HTTPS update signatures | MIT or Apache-2.0 |
| `aes-gcm` | tunnel | MIT or Apache-2.0 |
| `getrandom` (Windows) | Watra Flash | MIT or Apache-2.0 |
| `crossterm_winapi` (Windows) | Watra Flash | MIT |
| [ESP-IDF bootloader](flasher/bootloader.bin) for the ESP32-C6, as distributed with espflash 4.7.0 | Watra Flash | Apache-2.0 |
| [serialport](https://crates.io/crates/serialport/4.10.1) | Watra Flash | MPL-2.0 |

Watra Flash links unmodified serialport. Make the [corresponding source](https://crates.io/api/v1/crates/serialport/4.10.1/download) and MPL-2.0 notice available to recipients. It also contains the bootloader built by Espressif from ESP-IDF and changes only the flash size in its header and the hash that covers it. Include the [ESP-IDF license](https://github.com/espressif/esp-idf/blob/master/LICENSE).

## Redistributing binaries

The locked packages also include ISC, 0BSD and MIT-only code, and alternatives such as BSL-1.0, Zlib, BSD-1-Clause and Unlicense. In `unicode-ident`, Unicode-3.0 **also** applies to the Unicode data alongside the choice of MIT or Apache-2.0. Check each release against its actual build.

- Include [Watra’s license](LICENSE.md) and the applicable dependency license texts, copyright notices and required attributions with distributed binaries, including embedded WebAssembly. The inventory alone is insufficient.
- For Apache-2.0 material, include the license, preserve applicable notices, carry over relevant NOTICE contents and mark changes to modified files.
- Review binary inputs separately. The Rust licenses for the bindings do not describe every bundled archive. The ESP32-C6 build uses Espressif’s precompiled [Wi-Fi](https://github.com/espressif/esp32-wifi-lib/blob/master/LICENSE), [PHY](https://github.com/espressif/esp-phy-lib/blob/master/LICENSE) and [Bluetooth](https://github.com/espressif/esp32c6-bt-lib/blob/main/LICENSE) libraries. These upstream projects publish Apache-2.0 terms. Check the [ESP-IDF bootloader](https://github.com/espressif/esp-idf/blob/master/LICENSE) supplied by the version of `espflash` you distribute or install, and the copy in Watra Flash.

The [ESP32-C6 Bluetooth NOTICE](https://github.com/espressif/esp32c6-bt-lib/blob/main/NOTICE) credits [Apache Mynewt NimBLE](https://github.com/apache/mynewt-nimble).

> Copyright 2015-2021 The Apache Software Foundation
>
> Modifications Copyright 2017-2026 Espressif Systems (Shanghai) CO., LTD.
>
> This product includes software developed at
> The Apache Software Foundation (http://www.apache.org/).
>
> Portions of this software were developed at
> Runtime Inc, copyright 2015.

## Sources of knowledge

- The client for Cloudflare Tunnel was written after the source code of [cloudflared](https://github.com/cloudflare/cloudflared), Copyright Cloudflare, Inc., Apache-2.0, because the protocol has no public specification.
- The test of the Noise handshake uses a vector of [cacophony](https://github.com/haskell-cryptography/cacophony), which is in the public domain (Unlicense).
- Writing through the ROM loader and the layout of the image in Watra Flash follow [espflash](https://github.com/esp-rs/espflash) (MIT or Apache-2.0) and the [esptool documentation](https://docs.espressif.com/projects/esptool/en/latest/esp32c6/advanced-topics/serial-protocol.html).
- Constants, tables and further test vectors come from the RFCs that the code names next to them.

## Names

Watra is an independent project. It is unaffiliated with Apple, Cloudflare, Espressif and M5Stack. Their names appear here only to say what Watra works with.

- **Apple Home.** Apple, Apple Home, HomeKit, HomePod, iPhone and Siri are trademarks of Apple Inc. Watra has no certificate from Apple and is not a part of the MFi Program, so the iPhone warns about it when you add it. It is meant for your own devices at home. Review Apple’s accessory requirements before considering commercial distribution.
- **Cloudflare Tunnel.** Cloudflare is a trademark of Cloudflare, Inc. The client in Watra is unofficial and may stop working when Cloudflare changes something. You use the tunnel with your own account and under the terms that you have with Cloudflare.
- **ESP32.** Espressif and ESP32 are trademarks of Espressif Systems.
