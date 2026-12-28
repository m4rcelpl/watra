# Third-party software and names

[LICENSE.md](LICENSE.md) covers the code in this repository. The parts below belong to others and keep their own licenses. None of them is copied into this repository: Cargo downloads them for the build.

## Libraries

These are the ones that Watra uses directly. The libraries that they need in turn are in the three `Cargo.lock` files. All of them have permissive licenses.

| Library | Where | License |
|---|---|---|
| `esp-hal`, `esp-radio`, `esp-rtos`, `esp-alloc`, `esp-bootloader-esp-idf` | firmware | MIT or Apache-2.0 |
| `x25519-dalek` | firmware, hub, panel | BSD-3-Clause |
| `ed25519-dalek` | firmware | BSD-3-Clause |
| `chacha20poly1305`, `sha2`, `p256`, `crypto-bigint` | firmware, hub, panel | MIT or Apache-2.0 |
| `aes-gcm` | firmware | MIT or Apache-2.0 |

`esp-radio` contains the Wi-Fi and Bluetooth driver of Espressif as compiled files without source code. Espressif publishes these files under Apache-2.0. The boot loader, which `espflash` writes to the board, is a part of ESP-IDF and also has Apache-2.0.

Whoever passes on a compiled firmware, hub or panel has to add the license texts of the libraries inside.

## Sources of knowledge

- The client for Cloudflare Tunnel was written after the source code of [cloudflared](https://github.com/cloudflare/cloudflared), Copyright Cloudflare, Inc., Apache-2.0, because the protocol has no public specification.
- The test of the Noise handshake uses a vector of [cacophony](https://github.com/haskell-cryptography/cacophony), which is in the public domain (Unlicense).
- Constants, tables and further test vectors come from the RFCs that the code names next to them.

## Names

Watra is an independent project. Apple, Cloudflare and Espressif do not make, support, certify or endorse it. Their names appear here only to say what Watra works with.

- **Apple Home.** Apple, Apple Home, HomeKit, HomePod, iPhone and Siri are trademarks of Apple Inc. Watra has no certificate from Apple and is not a part of the MFi Program, so the iPhone warns about it when you add it. It is meant for your own devices at home. Whoever wants to sell accessories for Apple Home needs their own agreement with Apple.
- **Cloudflare Tunnel.** Cloudflare is a trademark of Cloudflare, Inc. The client in Watra is unofficial and may stop working when Cloudflare changes something. You use the tunnel with your own account and under the terms that you have with Cloudflare.
- **ESP32.** Espressif and ESP32 are trademarks of Espressif Systems.
