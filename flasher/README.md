# Watra Flash

A small program for the terminal that installs Watra on a board and updates it. It asks one question at a time, in Polish or English, and needs no other software.

## Start

| System | How |
|---|---|
| Windows | Double-click `Watra-Flash-Windows.exe` |
| macOS | Unpack `Watra-Flash-macOS.zip` and double-click **Watra Flash**. It opens in Terminal. The program is not notarized, so the first time allow it in System Settings, Privacy & Security |
| Linux | `chmod +x Watra-Flash-Linux && ./Watra-Flash-Linux`. Your user needs access to the serial port, usually through the `dialout` or `uucp` group |

Arrow keys choose, Enter continues, Esc goes back and `L` changes the language. Stop the Watra hub first, because both use the same USB port and the same identity.

Watra Flash finds suitable files in the current directory, next to itself and in `Downloads`. You can also drag a file into the window. It checks every file before it touches the board and never connects to the internet.

## Flash over USB

Choose **Install Watra on a board**, then the board, its model and the `.elf` file. Keep the cable connected until the end.

## What it does

- **Install** writes the bootloader, the partition table and the first application slot over USB, and resets the OTA selector. What is already the same stays untouched, and everything written is verified. It preserves Watra settings. Only use trusted ELF builds, which can run arbitrary firmware. The file from the firmware build is `firmware/target/<board>/riscv32imac-unknown-none-elf/release/watra-esp32c6`.
- **Update over USB** needs a running Watra device and a newer signed `.watra` release for its model. It uses the hub’s trial boot, confirmation and rollback procedure.
- **Update over the network** does the same at an address such as `192.168.1.20`. The board listens on UDP port 40404. It must already be paired over USB with the hub identity of this computer and user account. For any other board, open its panel at the same address, sign in with the PIN and choose the file in Settings. macOS may ask once whether Terminal can use the local network.

USB identification cannot distinguish boards with the same chip, so choose the model printed on the board.

Over USB you can also set the device name, Wi-Fi, panel PIN and Bluetooth password. Empty fields change nothing. A network without a password is an open one. Settings are applied in order after boot, so an error in a later one leaves earlier changes in place.

The program shares the identity and the list of paired devices in `~/.watra` with the hub. An unpaired board pairs with that identity over USB. A paired one needs its original hub identity for setup and updates. On Windows keep the directory in your private user profile with its inherited permissions.

## Build

Use current stable Rust, on Windows with MSVC. Run these commands in this directory.

```sh
cargo build --release --locked
cargo test --release --locked
```

The release profile is set for the smallest file. `bootloader.bin` is the ESP-IDF bootloader for the ESP32-C6 from espflash 4.7.0.

To compare the images with those of `espflash`, install it, build every board from `firmware/boards.txt` in the directories above and run `cargo test --release --locked -- --ignored`. See [third-party notices](../THIRD_PARTY.md) before distribution.
