# Watra roadmap and test coverage

[Polski](roadmap.pl.md) · [Watra](../README.md)

## Available today

- ESP32-C6 and M5Stack NanoC6 firmware, USB installation and pairing, encrypted USB, Wi-Fi and Bluetooth sessions, and a multi-controller desktop hub.
- Standalone setup network, browser panel, PIN access, separate Bluetooth control password and an optional Cloudflare Tunnel.
- Relay pulses and switches, revocable links and one optional Apple Home button per controller.
- Signed updates with trial boot and rollback, and up to seven days of chip temperature history on the controller. The hub keeps an independent hour in memory.
- Polish and English panels and project pages. The simulator supports development without hardware.

## Work under consideration

External temperature and humidity sensors, pin measurements in power-saving mode, PWM, persistent hub history, automation rules and additional boards. Other candidates include native iPhone Bluetooth access, Linux hub Bluetooth support and starting the hub as a service. Network pairing would require a separate security decision. Current hub pairing requires USB. The hub stays on loopback pending TLS and access controls.

## Hardware coverage

These are historical project test results. They do not certify every board or the current revision.

| Area | Previously exercised | Still to check |
| --- | --- | --- |
| Setup | USB installation, Wi-Fi success and failure, phone setup, PIN throttling, hub reset | Automatic captive portal on Android and iPhone, BOOT reset |
| Control | GPIO15 LED, Chrome on macOS, macOS Bluetooth recovery, five-minute wake cycle | LED states, relay idle and pulse behaviour, Android Bluetooth, phone mDNS |
| Tunnel | Board restarts and concurrent requests | Custom domain over mobile data, router restart, sustained operation |
| Updates | Rollback after crash, hang or missing confirmation, transfers over all three links, hub and browser upgrades | Phone upload, full release validation on every listed model including NanoC6 |
| Performance | USB activity can slow Wi-Fi | Power measurement and serial port scheduling |

A release needs a boot test of its own image on every [listed board](../firmware/boards.txt). An early failure before firmware rollback code runs can require USB recovery. See [update behaviour](protocol.en.md#firmware-updates).

Other open checks include lost acknowledgements on removal from a hub, BOOT timing near sleep and simultaneous PIN and Wi-Fi changes. Secure Boot and Flash Encryption remain disabled pending an explicit decision about irreversible eFuses.
