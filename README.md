# Watra

Własny, niezależny system smart home. Bez chmury, bez cudzych platform.

- **Firmware** bare metal na ESP32-C6 (Rust, bez ESP-IDF).
- **Hub**, jeden program bez zewnętrznych zależności poza kryptografią.
- **Front-end** w przeglądarce: temperatura, dioda RGB, piny, sieć Wi-Fi, stan łączy.
- **Trzy łącza naraz**: USB, Wi-Fi i Bluetooth. Gdy jedno zawiedzie, następne przejmuje ruch bez utraty poleceń.
- **Szyfrowanie od końca do końca** na każdym łączu, także na kablu.

## Start

Potrzebujesz Rusta z celami `riscv32imac-unknown-none-elf` i `wasm32-unknown-unknown`, `espflash`, `gzip`, a na macOS także Xcode Command Line Tools.

```sh
(cd firmware && cargo build --release)   # przygotuj oprogramowanie sterownika
tools/build-bridge.sh                    # pomocnik Bluetooth (macOS)
cargo run --release -p watra-hub         # uruchom panel na komputerze
```

Hub wypisze adres z kluczem dostępu. Uruchamiaj go w katalogu repozytorium albo wskaż oprogramowanie opcją `--firmware`.

Przy pierwszym uruchomieniu macOS zapyta, czy „Watra Bluetooth” może używać Bluetooth. Bez zgody działa USB i Wi-Fi.

## Nowy sterownik

1. Podłącz ESP32-C6 kablem USB. Panel na komputerze pokaże **Nowe ESP na USB**. Kliknij **Wgraj Watrę**.
2. Możesz od razu podać nazwę, sieć Wi-Fi, PIN i hasło Bluetooth. Sterownik trafi wtedy także do huba.
3. Jeśli tego nie zrobisz, sterownik utworzy otwartą sieć `Watra-xxxxxxxx`. Połącz z nią telefon. Strona konfiguracji powinna otworzyć się sama, a jeśli nie, wejdź na `http://192.168.4.1`.
4. Podaj sieć domową i ustal PIN. Sterownik najpierw sprawdza połączenie i dopiero wtedy zapisuje. Na końcu pokaże swój adres w sieci domowej.

Od tej chwili sterownik działa sam, bez komputera i bez huba. Zrób konfigurację od razu po podłączeniu: do tego momentu może ją zrobić każdy w zasięgu.

Zasilaj go potem z ładowarki. Gdy jest podłączony do komputera z działającym hubem, ruch na USB zagłusza radio i panel w telefonie działa wolniej.

## Panel sterownika

Otwórz adres sterownika albo `http://watra-<identyfikator>.local` i podaj PIN. Telefon robi to tylko raz. W panelu są też wszystkie ustawienia: nazwa, sieć, PIN, Bluetooth, dostęp z internetu, ponowne uruchomienie i ustawienia fabryczne.

- PIN ma co najmniej 6 znaków, mogą to być też litery. Oczywiste, jak `123456`, są odrzucane. Zmiana PIN-u wylogowuje wszystkie inne telefony.
- Po 5 błędnych próbach logowanie zamyka się na 30 s, a każda następna wydłuża przerwę, najwyżej do godziny.
- Nie pamiętasz PIN-u albo zmieniłeś router? Przytrzymaj przycisk BOOT przez 10 sekund. Dioda miga na czerwono, a potem sterownik wraca do ustawień fabrycznych. Bez kasowania ustawienia zmienisz z huba po kablu albo przez Bluetooth telefonem, który zalogował się wcześniej PIN-em.

## Bluetooth z telefonu

Po ustawieniu osobnego hasła Bluetooth można sterować także bez sieci Wi-Fi. Samo to hasło pozwala tylko sterować i tylko przez Bluetooth. Telefon zalogowany PIN-em może przez Bluetooth wszystko. Przeglądarki pozwalają na to tylko na stronie z HTTPS, więc panel trzeba raz otworzyć przez dostęp z internetu. Potem działa też bez sieci. Obsługuje to Chrome na Androidzie i na komputerze. Safari na iPhonie nie obsługuje Bluetooth na stronach.

## Hub

Hub jest dodatkiem: zbiera wiele sterowników w jednym miejscu. Kliknij **Dodaj do huba**, gdy sterownik jest na kablu. Usunięcie z huba nie kasuje ustawień sterownika, który ma PIN.

Hub trzyma klucze i listę sterowników w `~/.watra`. **Zrób kopię tego katalogu**: bez `hub.key` każdy sterownik trzeba dodać od nowa.

## Panel z internetu

Ten sam panel może działać spoza domu, przez Cloudflare Tunnel, bez otwierania portów i bez dodatkowego urządzenia. Potrzebna jest domena w Cloudflare.

1. W panelu Cloudflare (Zero Trust, Networks, Tunnels) utwórz tunel typu Cloudflared i skopiuj jego token.
2. W tunelu dodaj publiczną nazwę, na przykład `brama.example.com`, z usługą `http://localhost`. Watra nie używa tego adresu, ale Cloudflare go wymaga.
3. Na stronie sterownika, w części **Dostęp z internetu**, wpisz domenę i token.
4. Otwórz domenę w telefonie i podaj PIN. Przy dostępie z internetu wybierz dłuższy, na przykład z kilku słów.

Szczegóły i ryzyka opisuje [docs/tunnel.md](docs/tunnel.md).

## Dokumentacja

- [agent.md](agent.md): zasady repozytorium
- [docs/protocol.md](docs/protocol.md): protokół i model zagrożeń
- [docs/tunnel.md](docs/tunnel.md): dostęp z internetu
- [PLAN.md](PLAN.md): co dalej
