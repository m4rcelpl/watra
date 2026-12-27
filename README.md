# Watra

Własny, niezależny system smart home. Bez chmury, bez cudzych platform.

- **Firmware** bare metal na ESP32-C6 (Rust, bez ESP-IDF).
- **Hub**, jeden program bez zewnętrznych zależności poza kryptografią.
- **Front-end** w przeglądarce: temperatura, dioda RGB, piny, sieć Wi-Fi, stan łączy.
- **Trzy łącza naraz**: USB, Wi-Fi i Bluetooth. Gdy jedno zawiedzie, następne przejmuje ruch bez utraty poleceń.
- **Szyfrowanie od końca do końca** na każdym łączu, także na kablu.

## Start

Potrzebujesz Rusta z celem `riscv32imac-unknown-none-elf`, `espflash`, a na macOS także Xcode Command Line Tools.

```sh
tools/flash.sh                       # wgraj firmware na podłączoną płytkę
tools/build-bridge.sh                # pomocnik Bluetooth (macOS)
cargo run --release -p watra-hub     # uruchom hub
```

Hub wypisze adres z kluczem dostępu. Otwórz go, kliknij **Sparuj**, a potem ustaw sieć Wi-Fi na stronie sterownika. Od tej chwili kabel jest potrzebny tylko do zasilania.

Przy pierwszym uruchomieniu macOS zapyta, czy „Watra Bluetooth” może używać Bluetooth. Bez zgody działa USB i Wi-Fi.

Hub trzyma klucze i listę sterowników w `~/.watra`. **Zrób kopię tego katalogu**: bez `hub.key` każdy sterownik trzeba sparować od nowa.

## Dokumentacja

- [agent.md](agent.md): zasady repozytorium
- [docs/protocol.md](docs/protocol.md): protokół i model zagrożeń
- [PLAN.md](PLAN.md): co dalej
