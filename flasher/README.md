# Watra Flash

Build on Windows (MSVC), Linux or macOS with current stable Rust. Run these commands in this directory.

```sh
cargo build --release --locked
cargo test --release --locked
```

The executable is `target/release/watra-flash` (`.exe` on Windows). On macOS run `tools/build-flasher-app.sh` from the repository root instead. It makes `flasher/target/Watra Flash.app` with the icon, which opens without a Terminal window. The signature is local only, so another Mac warns about an unknown developer until the app is signed with an Apple Developer ID and notarized.

The GUI, USB flasher, logo and partition table are embedded. The application uses local files only. No separate espflash installation, running hub or internet connection is needed. Linux needs access to the serial port and a desktop file chooser portal.

## Flash over USB

1. Stop the hub and close serial monitors. Use the same user account as the hub. The app shares its default `~/.watra` identity and paired device list. On Windows keep the directory in your private user profile with its inherited permissions.
2. Connect the board through its native Espressif USB Serial/JTAG port. Select the port and the exact board model printed on the board. USB identification alone cannot distinguish boards with the same chip.
3. Choose a mode and a local file. **Full install** writes the bootloader, partition table and first application slot, and resets the OTA selector. It preserves Watra settings. Only use trusted ELF builds, which can run arbitrary firmware. The file from the firmware build is `firmware/target/<board>/riscv32imac-unknown-none-elf/release/watra-esp32c6`. **Update** requires a running Watra device and a newer signed `.watra` release for that model. It uses the hub’s trial boot, confirmation and rollback procedure over USB.
4. Optionally expand advanced settings for the device name, Wi-Fi SSID and password, panel PIN and Bluetooth password. Blank settings are skipped. An SSID without a password selects an open network. Settings are applied in order after boot. An error in a later step leaves earlier changes in place.
5. Press **Flash** and keep USB connected until completion. An unpaired board pairs with the local hub identity over USB. An existing pairing requires its original hub identity for setup and updates.

## Update over the local network

Choose **Local network**, enter the address of the board, such as `192.168.1.20`, and choose a signed `.watra` release. The model comes from the board. The same encrypted session, trial boot, confirmation and rollback as over USB apply.

- The board must already run Watra and be paired over USB with the hub identity of this computer and user account. For any other board, open its panel at the same address, sign in with the PIN and choose the file in Settings.
- A full install always needs USB, because only the bootloader can write it.
- Stop the hub first. Otherwise both use the same identity and take the connection from each other. A running hub can bring the update by itself.
- macOS asks once for access to the local network. The board listens on UDP port 40404.

## Tests

To test ELF conversion, first build every board from `firmware/boards.txt` in the directories above, then run `cargo test --release --locked -- --ignored`. See [third-party notices](../THIRD_PARTY.md) before distribution.
