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
tools/build-installer.sh                 # zbuduj firmware każdej płytki, bez wgrywania
tools/build-bridge.sh                    # pomocnik Bluetooth (macOS)
cargo run --release -p watra-hub         # uruchom panel na komputerze
```

Hub wypisze adres z kluczem dostępu. Uruchamiaj go w katalogu repozytorium albo wskaż oprogramowanie opcją `--firmware`.

Przy pierwszym uruchomieniu macOS zapyta, czy „Watra Bluetooth” może używać Bluetooth. Bez zgody działa USB i Wi-Fi.

## Nowy sterownik

1. Podłącz ESP32-C6 kablem USB do komputera, na którym działa hub: to on instaluje, a nie przeglądarka. Jeśli płytka nie odpowie jako Watra, hub zrestartuje ją, żeby odczytać typ układu i rozmiar pamięci. Wybierz **M5Stack NanoC6** albo **Standardowy ESP32-C6** (RGB na GPIO15). Identyfikator USB nie rozróżnia tych płytek.
2. Możesz od razu podać nazwę, sieć Wi-Fi, PIN i hasło Bluetooth. Kliknij **Zainstaluj Watrę** i potwierdź nadpisanie oprogramowania. Karta pokazuje kroki i procent zapisu, także po odświeżeniu strony. Po restarcie hub automatycznie sparuje nowy sterownik.
3. Jeśli pominiesz ustawienia, otwórz **Ustawienia** sterownika w hubie i skonfiguruj Wi-Fi oraz PIN przez USB. Sterownik zapamięta sieć dopiero po udanym połączeniu. PIN umożliwia dostęp do panelu sterownika z telefonu.

Zasilaj go potem z ładowarki. Gdy jest podłączony do komputera z działającym hubem, ruch na USB zagłusza radio i panel w telefonie działa wolniej.

## Panel sterownika

Otwórz adres sterownika albo `http://watra-<identyfikator>.local` i podaj PIN. Telefon robi to tylko raz. Panel ma trzy zakładki: **Sterowanie**, **Piny** i **Ustawienia**. Na górze widać, czy działa Wi-Fi, dostęp z internetu i Bluetooth: zielona kropka znaczy, że tak. Dotknięcie prowadzi od razu do ustawień tego połączenia.

- PIN ma co najmniej 6 znaków, mogą to być też litery. Oczywiste, jak `123456`, są odrzucane. Zmiana PIN-u wylogowuje wszystkie inne telefony.
- Po 5 błędnych próbach logowanie zamyka się na 30 s, a każda następna wydłuża przerwę, najwyżej do godziny.
- Nie pamiętasz PIN-u albo zmieniłeś router? Przytrzymaj przycisk BOOT przez 10 sekund. Dioda miga na czerwono, a potem sterownik wraca do ustawień fabrycznych. Bez kasowania ustawienia zmienisz z huba po kablu albo przez Bluetooth telefonem, który zalogował się wcześniej PIN-em.

## Przyciski i linki dla rodziny

1. Podłącz przekaźnik do wolnego pinu. W zakładce **Sterowanie** wybierz **Dodaj przycisk**, podaj nazwę i pin.
2. Wybierz działanie. Brama i domofon potrzebują krótkiego impulsu, lampa przełącznika. Impuls kończy sam sterownik, więc zerwane połączenie nie zostawi włączonego przekaźnika.
3. Sprawdź przekaźnik, zanim podłączysz bramę. Po zapisaniu ma być wyłączony. Jeśli od razu się załączył, zmień ustawienie **Przekaźnik załącza**.
4. W **Udostępnij lub zmień** utwórz link, osobny dla każdej osoby. Otwiera on stronę tylko z tym jednym przyciskiem, bez PIN-u. Można ją dodać do ekranu głównego telefonu.

Link działa jak klucz: kto go ma, ten może użyć przycisku. Cofniesz go w tym samym miejscu, a zmiana PIN-u go nie cofa. Link działa tam, gdzie był otwarty panel. Żeby działał wszędzie, otwórz panel przez swoją domenę i utwórz go tam. W sieci domowej powstają linki tylko na dom.

Po restarcie wszystkie przekaźniki są wyłączone. Sam moduł przekaźnika może jednak drgnąć, zanim sterownik ustawi piny. Gdy ma to znaczenie, daj na pin rezystor podciągający do stanu spoczynku. Dla przycisków panel proponuje tylko piny, które nie wpływają na start układu.

## Dioda na płytce

| Światło | Znaczenie |
|---|---|
| Zielone | Wszystko działa |
| Miga na zielono | Uruchamia się albo łączy z siecią |
| Żółte | Działa w domu, ale nie z internetu |
| Czerwone | Nie może połączyć się z siecią Wi-Fi |
| Miga na niebiesko | Czeka na pierwszą konfigurację |
| Szybko miga na czerwono | Trzymasz BOOT, zaraz skasuje ustawienia |
| Mocne białe przez 5 s | Ktoś nacisnął **Zaświeć diodę** w ustawieniach panelu |
| Białe | Włączył ją Twój przycisk |

Diodę możesz wybrać zamiast pinu, gdy dodajesz przycisk, na przykład żeby wypróbować Apple Home bez przekaźnika. Włączona świeci na biało, wyłączona wraca do pokazywania stanu.

Poza trzema ostatnimi świeci najsłabiej, jak potrafi. W trybie oszczędzania energii jest we śnie zgaszona.

## Bluetooth z telefonu

Po ustawieniu osobnego hasła Bluetooth można sterować także bez sieci Wi-Fi. Samo to hasło pozwala tylko sterować i tylko przez Bluetooth. Telefon zalogowany PIN-em może przez Bluetooth wszystko. Przeglądarki pozwalają na to tylko na stronie z HTTPS, więc panel trzeba raz otworzyć przez dostęp z internetu. Potem działa też bez sieci. Obsługuje to Chrome na Androidzie i na komputerze. Safari na iPhonie nie obsługuje Bluetooth na stronach.

## Hub

Hub jest dodatkiem: zbiera wiele sterowników w jednym miejscu. Kliknij **Dodaj do huba**, gdy sterownik jest na kablu. Usunięcie z huba nie kasuje ustawień sterownika, który ma PIN.

Hub trzyma klucze i listę sterowników w `~/.watra`. **Zrób kopię tego katalogu**: bez `hub.key` każdy sterownik trzeba dodać od nowa.

## Panel z internetu

Ten sam panel może działać spoza domu, przez Cloudflare Tunnel, bez otwierania portów i bez dodatkowego urządzenia. Potrzebna jest domena w Cloudflare.

1. W panelu Cloudflare otwórz **Networking → Tunnels**, wybierz **Create a tunnel** i skopiuj całe polecenie instalacji. Jest w nim token. Niczego nie instaluj.
2. W tunelu, w zakładce **Routes**, wybierz **Add route → Published application**. Podaj na przykład `brama.example.com`, a jako Service URL `http://localhost`. Watra nie używa tego adresu, ale Cloudflare go wymaga.
3. W panelu sterownika dotknij **Internet** na górze, wpisz domenę i wklej skopiowane polecenie. Zielona kropka znaczy, że sterownik połączył się z Cloudflare.
4. Otwórz domenę w telefonie i podaj PIN. Przy dostępie z internetu wybierz dłuższy, na przykład z kilku słów.

Szczegóły i ryzyka opisuje [docs/tunnel.md](docs/tunnel.md).

## Dokumentacja

- [AGENTS.md](AGENTS.md): zasady repozytorium
- [docs/protocol.md](docs/protocol.md): protokół i model zagrożeń
- [docs/tunnel.md](docs/tunnel.md): dostęp z internetu
- [PLAN.md](PLAN.md): co dalej
- [SECURITY.md](SECURITY.md): jak zgłosić lukę w zabezpieczeniach (po angielsku)

## Autorstwo i licencje

Watrę stworzył Marcel Garbarczyk (Babui). Copyright (c) 2026, Babui Marcel Garbarczyk (Watra).

Kod Watry jest dostępny na licencji [BSD-3-Clause](LICENSE.md). Możesz go używać, zmieniać i sprzedawać, także w produktach z zamkniętym kodem.

- Przekazując kod źródłowy, zachowaj informację o prawach autorskich, warunki licencji i wyłączenie odpowiedzialności.
- Do gotowej aplikacji lub firmware’u dołącz pełną treść licencji z informacją o prawach autorskich w dokumentacji lub innych przekazywanych materiałach.
- Nie używaj nazwiska autora ani współtwórców do promowania produktu lub sugerowania ich poparcia bez uprzedniej pisemnej zgody.

Tekst i ilustracje w README, PLAN i dokumentach Markdown w katalogu docs udostępniamy na [CC BY 4.0](DOCUMENTATION-LICENSE.md). Przykłady kodu, polecenia i fragmenty konfiguracji Watry pozostają na licencji kodu.

Zobacz też [zasady dystrybucji komercyjnej](COMMERCIAL.md) i [używania nazwy i logo](TRADEMARKS.md).

## Wsparcie projektu

Wsparcie finansowe jest dobrowolne. Dostęp do kodu, funkcji, wydań i poprawek bezpieczeństwa nie wymaga wpłaty. Możesz też [pomóc w rozwoju Watry](CONTRIBUTING.md), testując ją na swojej płytce, poprawiając instrukcje lub zgłaszając błędy. Problemy z bezpieczeństwem [zgłaszaj prywatnie](SECURITY.md).

Watra to niezależny projekt. Nie jest powiązana z Apple, Cloudflare ani Espressif, a Apple jej nie certyfikowało. Cudze biblioteki, ich licencje i znaki towarowe opisuje [THIRD_PARTY.md](THIRD_PARTY.md) (po angielsku).
