# Installing and using Watra

[Polski](guide.pl.md) · [Watra](../README.md)

## Install over USB

Use a data cable, an ESP32-C6 with at least 4 MB of flash, and a computer with Rust (edition 2024), rustup and gzip. The macOS Bluetooth helper also needs Xcode Command Line Tools. Run from the repository root.

```sh
rustup target add riscv32imac-unknown-none-elf wasm32-unknown-unknown
cargo install espflash --locked
tools/build-installer.sh
# Optional, macOS only
tools/build-bridge.sh
cargo run --release --locked -p watra-hub
```

1. Open the private URL that the hub prints in a terminal. When its output goes to a file or a log, it prints only the location of the key, `~/.watra/access.key`. Keep the access key out of screenshots and logs. The hub handles USB installation on this computer.
2. Connect the board. The hub can reset an unrecognised board to identify the chip and flash size. Select **Standard ESP32-C6** (RGB on GPIO15) or **M5Stack NanoC6**. USB identification cannot distinguish them.
3. Enter a name, 2.4 GHz Wi-Fi network, PIN and optionally a Bluetooth password. Select **Install Watra**. Confirm only after checking the model. This overwrites the firmware and may erase data.
4. The hub pairs over USB after restart. If you skipped Wi-Fi or the PIN, set them in **Settings** while connected. The controller saves a network only after connecting successfully.

The hub looks for firmware under `firmware/` unless you pass `--firmware`. Once configured, you can power the board from a USB charger. An open hub serial port can slow down radio traffic.

## Set up an unpaired board

If Watra is already installed on a new or reset board, join `Watra-<id>` and open <http://192.168.4.1>. Select a 2.4 GHz network that allows WPA2, set a PIN and choose **Test and save**. Note the controller address within two minutes, then switch back to your home network.

Anyone nearby can attempt setup or imitate the open network. Prefer USB when others are in range. See the [threat model](protocol.en.md#threat-model).

## Open the controller panel

Open the controller IP address or `http://watra-<id>.local/` and enter the PIN. The browser remembers access. Select **EN** or **PL** to change languages. Save changes first because switching reloads the page.

- **Controls** shows buttons and chip temperature. The controller chart covers an hour, a day or seven days of operation. The hub has its own one-hour history. The sensor measures the chip temperature, not room temperature.
- **Pins** lets you inspect individual pins, set outputs and measure voltage on supported inputs.
- **Settings** includes connections, credentials, identification and firmware updates. The connection indicators open the corresponding settings.

Use at least six characters for the PIN, four of them different. Phones show a numeric keyboard. Select **PIN with letters** for the full one. Simple sequences and common patterns are rejected. After five failures the wait starts at 30 seconds and increases up to an hour. Changing the PIN signs out other phones.

If you lose access, try the paired hub over USB or a previously authorised phone over Bluetooth. Holding BOOT for ten seconds resets the board and erases its configuration.

## Buttons and links

1. Under **Controls → Add button**, name a free pin or choose **Onboard LED** for a test without a relay.
2. Select a timed pulse for a gate or intercom, or an on/off switch for a light. The controller ends pulses even if the connection drops.
3. Check that the relay stays off after saving and restarting before connecting equipment. If it switches on when saved, change **Relay active level**. A relay can briefly activate before firmware sets the initial pin level. Check the hardware idle state separately.
4. Under **Share or edit**, create a separate link for each person. Copy it now or let them scan the QR code. They can add the page to their home screen.

Anyone with the link can operate that one button without a PIN. Revoke links individually. Changing the PIN leaves them active. Local links work at home. For remote links, first open the controller panel through your [tunnel domain](tunnel.en.md) and create them there. [Apple Home](apple-home.en.md) has its own access list.

## LED signals

| Light | Meaning |
| --- | --- |
| Green | Ready |
| Flashing green | Starting or connecting |
| Yellow | Local access works but the tunnel is down |
| Red | Wi-Fi connection failed |
| Flashing blue | Waiting for setup |
| Rapid red flashes | BOOT held, reset imminent |
| Bright white for five seconds | **Light up LED** in Settings |
| Steady white | Onboard LED button active |

The status indicator is normally dim. It goes out during deep sleep and resumes when the LED button is turned off.

## Desktop hub

Use **Add to hub** with the controller connected over USB. On macOS, grant Bluetooth access to Watra Bluetooth if you want that transport. USB and Wi-Fi work without it. Keep a private backup of `~/.watra`. Losing `hub.key` means pairing each controller again. Removing a controller from the hub leaves it independent if it has a PIN. Without a PIN it resets.

To connect to the running demo, open a second terminal and run

```sh
cargo run --locked -p watra-hub -- --simulator /tmp/watra-demo.sock
```

## Bluetooth from a phone

Set a separate Bluetooth password to enable phone access. It permits control only. A phone previously signed in with the PIN can change settings too. Open the HTTPS panel once through your domain so the browser can cache it for offline use. Use Chrome on Android or desktop. Use Wi-Fi on iPhone.

## Signed updates

Choose a matching `.watra` file in Settings or use a release that the hub finds under `~/.watra-release` (override with `--releases`). Keep the page open during upload. Select the same file to resume an interrupted transfer. Restart turns outputs off. The sender checks that previous connections return before confirming the new version. An unconfirmed trial normally rolls back after ten minutes. See [update details and limits](protocol.en.md#firmware-updates).
