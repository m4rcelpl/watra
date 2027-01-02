# Watra: zasady repozytorium

Watra to niezależny system smart home inspirowany Home Assistantem: własny firmware na mikrokontrolery, własny hub i własny front-end. Ten plik obowiązuje ludzi i agentów.

## Najważniejsze zasady

1. **Piszemy sami.** Biblioteka zewnętrzna wchodzi tylko wtedy, gdy jest niezbędna i wyraźnie zmniejsza ilość kodu, który utrzymujemy. Każda nowa zależność wymaga zgody właściciela, licencji bez obowiązku otwierania kodu (na przykład MIT, Apache-2.0, BSD) i wpisu w tabeli poniżej oraz w `THIRD_PARTY.md`.
2. **Żadnej chmury i żadnego cudzego oprogramowania w działaniu.** System ma działać w całości bez internetu. Wyjątki to Cloudflare Tunnel i pobieranie podpisanych aktualizacji z watra.cc. Oba są opcjonalne i domyślnie wyłączone.
3. **Bezpieczeństwo przed wygodą.** Nie wolno dodać ścieżki, która omija szyfrowaną sesję, nawet tymczasowo i do testów.
4. **Redundancja.** Każda funkcja sterownika działa tak samo przez USB, Wi-Fi i Bluetooth. Nic nie może zależeć od jednego łącza.
5. **Prosto.** Najpierw szukamy rozwiązania, które usuwa kod. Bez warstw i opcji „na przyszłość”.

## Zależności

| Zależność | Gdzie | Dlaczego |
|---|---|---|
| `esp-radio` | firmware | Sterownik Wi-Fi i Bluetooth, zatwierdzony wyjątek. Zawiera zamknięte pliki binarne Espressif |
| `esp-hal`, `esp-rtos`, `esp-alloc` | firmware | Wymaga ich `esp-radio`: rejestry, przełączanie zadań sterownika, pamięć. Skoro są, używamy też sterowników peryferiów z `esp-hal` |
| `esp-bootloader-esp-idf` | firmware | Tylko nagłówek obrazu, który sprawdza bootloader. Sam bootloader wgrywa `espflash` |
| `x25519-dalek`, `chacha20poly1305`, `sha2` | protokół | Prymitywy kryptograficzne. Tych nie piszemy sami nigdy: błąd w nich jest niewidoczny, a skutki pełne |
| `p256` | protokół, tunel, sterownik, symulator | Prymityw: logowanie PIN-em (SPAKE2), TLS do Cloudflare i podpis wydań firmware'u |
| `ed25519-dalek`, `crypto-bigint` | Apple Home | Prymitywy, których wymaga Apple: podpisy i liczby 3072-bitowe do parowania kodem. `crypto-bigint` i tak wchodzi już z `p256` |
| `p384` | firmware | Podpisy TLS serwera aktualizacji watra.cc |
| `aes-gcm` | tunel | Prymityw. Cloudflare nie przyjmuje połączenia TLS bez niego |
| `serialport`, `getrandom`, `crossterm_winapi` | Watra Flash | Porty USB, a na Windows także losowość i pojedyncze klawisze w konsoli. Zatwierdzony wyjątek dla niezmienionego `serialport` (MPL-2.0) |

Hub i front-end nie mają żadnych innych zależności. Narzędzia do budowania: Rust (także cel `wasm32-unknown-unknown`), `espflash` (używa go też hub do wgrywania), Xcode Command Line Tools (pomocnik Bluetooth), Node tylko do sprawdzania składni.

Sami napisaliśmy między innymi: handshake Noise i sesję, logowanie hasłem SPAKE2, COBS, ARP/IPv4/ICMP/UDP/DHCP/TCP/mDNS, serwer DHCP i DNS sieci konfiguracyjnej, host BLE (HCI, L2CAP, ATT, GATT), zapis ustawień we flashu, dwa serwery HTTP, klienta TLS 1.3 i serwer HTTP/2 dla tunelu, JSON, kod QR i wykres, a w Watra Flash interfejs w terminalu, obraz programu z pliku ELF i zapis przez program ładujący w ROM.

## Układ

| Katalog | Zawartość |
|---|---|
| `crates/watra-proto` | Protokół wspólny dla sterownika i huba |
| `crates/watra-node` | Logika sterownika bez sprzętu: parowanie, sesje, żądania, ustawienia |
| `crates/watra-net` | Stos IPv4 dla sterownika |
| `crates/watra-panel` | Panel WWW, który sterownik podaje sam: HTTP, pliki strony i strona jednego przycisku dla kogoś z linkiem |
| `crates/watra-tunnel` | Klient Cloudflare Tunnel: TLS 1.3, HTTP/2 i rejestracja, bez gniazd |
| `crates/watra-hap` | Jeden przycisk w Apple Home: protokół HAP, bez gniazd |
| `crates/watra-json` | JSON dla huba i Apple Home |
| `crates/watra-ble` | Host BLE dla sterownika |
| `crates/watra-sim` | Symulowany sterownik, ta sama logika co w firmwarze |
| `firmware` | ESP32-C6, osobny workspace, bo buduje się na inny procesor |
| `firmware/browser` | Protokół Watra dla przeglądarki (WebAssembly), buduje go `watra-panel` |
| `flasher` | Watra Flash, program w terminalu dla Windows, Linuksa i macOS. Osobny workspace, bo budujemy go na jak najmniejszy rozmiar |
| `hub` | Serwer: łącza, wybór trasy, API, serwer strony |
| `web` | Front-end bez etapu budowania, wkompilowany w hub i w sterownik. Różni je tylko `connection.js` |
| `landing` | Strona projektu dla Cloudflare Pages: same pliki statyczne. Po zmianie na `main` Pages uruchamia `tools/build-site.mjs`, który dokłada firmware stabilnych wydań i zapisuje całość w `dist/site`. Nagłówki bezpieczeństwa są w `_headers` |
| `dist` | Lokalne programy dla macOS i obrazy ELF z `tools/build-dist.sh`, pomijane przez Git |
| `hub/bridge/macos` | Pomocnik Bluetooth, bo macOS wymaga aplikacji ze zgodą użytkownika |

`docs/protocol.md` opisuje protokół i model zagrożeń, `docs/tunnel.md` dostęp z internetu, `docs/apple-home.md` przycisk w Apple Home, `docs/roadmap.pl.md` kolejne kroki. `LICENSE.md` to licencja kodu BSD-3-Clause, `DOCUMENTATION-LICENSE.md` określa licencję dokumentacji CC BY 4.0, `CONTRIBUTING.md` opisuje zasady przyjmowania zmian, `SECURITY.md` mówi, jak zgłosić lukę, a `THIRD_PARTY.md`, co należy do innych.

## Zasady kodu

- Kod, komentarze i commity po angielsku. Dokumentacja przechodzi na angielski: nowe pliki piszemy już po angielsku. Teksty interfejsu po polsku i angielsku. Sprawdź obie wersje, w tym panel offline.
- Komentarz mówi **dlaczego**, nie co. Zwykłe zdania, bez żargonu.
- `unsafe` jest zabronione poza `firmware/`. Tam każdy blok ma komentarz `// Safety:`.
- Dane z zewnątrz (radio, kabel, przeglądarka) nigdy nie mogą wywołać paniki. Do ich czytania służy `codec::Reader`, a nie indeksowanie.
- Pętla główna firmware'u nigdy nie czeka. Każdy moduł ma `poll`, który od razu wraca.
- Nowa funkcja sterownika to nowa encja w `firmware/src/board.rs`. Hub i front-end nie powinny wymagać zmian, chyba że pojawia się nowy rodzaj encji.
- Po restarcie wszystkie wyjścia są wyłączone.
- Front-end: tekst wstawiamy przez `textContent`, nigdy przez `innerHTML`. CSP zabrania skryptów i stylów w HTML.

## Zasady bezpieczeństwa

- Klucze, hasła i `~/.watra` nie trafiają do repo, logów ani komunikatów błędów.
- Parowanie z hubem działa tylko przez kabel USB. Ustawienia zmienia hub albo telefon zalogowany PIN-em, zawsze w zaszyfrowanej sesji.
- Logowanie nigdy nie wysyła PIN-u ani hasła Bluetooth, tylko dowód (SPAKE2), a sterownik zapisuje sam weryfikator. Nowy PIN i nowe hasło idą wyłącznie w zaszyfrowanej sesji, bo to sterownik odrzuca zbyt proste. Każda droga logowania ma limit prób.
- Panel w sieci i w internecie wymaga PIN-u. Link od właściciela otwiera bez PIN-u tylko jeden przycisk i nic więcej, a lista jego praw w `web.rs` jest zamknięta: nowe żądanie nigdy nie trafia do niej samo. Klucz telefonu albo linku, który powstał bez HTTPS, działa tylko w domu. Hasło Bluetooth pozwala tylko sterować i tylko przez Bluetooth. Zmiana hasła, parowanie i reset od razu unieważniają rozpoczęte logowania i cudzą konfigurację.
- Nową sieć zapisujemy dopiero wtedy, gdy działa.
- Pakiet, którego nie da się uwierzytelnić, odrzucamy po cichu, bez odpowiedzi. Wyjątkiem są pytanie `ASK` i odmowa logowania, bo człowiek musi wiedzieć, co zrobić.
- Hub nasłuchuje tylko na `127.0.0.1`, dopóki nie ma TLS.
- Panel działa, gdy ustawiono PIN, a wcześniej tylko w sieci, którą nowy sterownik tworzy sam. Bluetooth dla telefonów, tunel i Apple Home są domyślnie wyłączone. Przez HTTP panelu i tunelu idą tylko pliki strony i zaszyfrowane pakiety sesji, nigdy jawne polecenia, stan ani hasła.
- Apple Home ma własną szyfrowaną sesję, bo wymaga tego Apple, i działa tylko przez Wi-Fi. Daje tyle co link: jeden przycisk i nic więcej.
- Zmiana w protokole wymaga testu, który próbuje go oszukać, a zmiana niezgodna wstecz nowej wartości w `Link::prologue`.
- Nie palimy eFuse'ów (Secure Boot, Flash Encryption) bez wyraźnej zgody właściciela. Tego nie da się cofnąć.

## Praca

- Przed commitem uruchamiamy `tools/check.sh --changed`, czyli tylko to, co zmiana mogła zepsuć. Przed scaleniem do `main` uruchamiamy raz pełne `tools/check.sh`. Nie powtarzamy sprawdzenia, jeśli od ostatniego nic się nie zmieniło.
- Wyjątek dla strony projektu. Jeśli każdy zmieniony plik znajduje się w `landing/` lub jest nim `tools/build-site.mjs`, przed scaleniem do `main` wystarczą `tools/check.sh --changed` i udane zbudowanie strony poleceniem `node tools/build-site.mjs`. Pomijamy wtedy pełne `tools/check.sh`.
- Płytka: raz, na końcu zadania, gdy kod jest gotowy i przeszedł `tools/check.sh`, i tylko gdy zmiana trafia do firmware'u. Wtedy `tools/flash.sh esp32c6` albo `nanoc6` (najpierw zatrzymaj hub). Wcześniej używamy symulatora. Częściej wgrywamy tylko wtedy, gdy błąd widać wyłącznie na sprzęcie (radio, usypianie, piny).
- Recenzja przez innego agenta, zawsze jeden recenzent naraz. Te limity mają pierwszeństwo przed skillami (`sol-loop`, `full-send`), a więcej rund lub recenzentów tylko na wyraźną prośbę właściciela:

  | Zmiana | Rundy |
  |---|---|
  | Teksty, dokumentacja, CSS, komentarze | 0 |
  | Zwykła zmiana, także w firmwarze | 1. Poprawki sprawdza autor testem, bez kolejnej rundy |
  | Kryptografia, logowanie, uprawnienia, parowanie, aktualizacje (OTA) | do 3. Kolejna tylko po istotnej poprawce, nigdy dla drobiazgów |

  Jeśli po ostatniej rundzie zostaje istotny problem, nie scalamy, tylko pytamy właściciela.
- Nowa płytka z ESP32-C6 to wiersz w `firmware/boards.txt` (nazwa cechy i model), taka sama cecha w `firmware/Cargo.toml` oraz jej piny i model w `firmware/src/board.rs`. Budowanie, testy, instalator w panelu, wydania i aktualizacje bez kabla biorą ją z tej listy. Nie wpisujemy płytek nigdzie indziej.
- Wydanie (`tools/release.sh`) obejmuje wybrane modele lub wszystkie (`all`). Wydanie stabilne wymaga uruchomienia obrazu na każdym wybranym modelu. Wydanie wstępne (`--preview`) można podpisać bez sprzętu i opublikować jako GitHub prerelease do ręcznych testów, bez aktualizacji kanału stabilnego. Zmiany wspólne wydajemy dla wszystkich modeli, których dotyczą.
- Bez sprzętu: `cargo run -p watra-sim -- /tmp/sim.sock "Test"` i `cargo run -p watra-hub -- --simulator /tmp/sim.sock`.
- Panel bez sprzętu: symulator podaje go na `http://127.0.0.1:8480`.
- Aktualizacja bez sprzętu: `cargo run -p watra-sim --example simulated_release -- 1 /tmp/wydania` robi wydanie dla symulatora, a hub czyta je z `--releases /tmp/wydania`.
- Praca nad stroną bez przebudowy: `cargo run -p watra-hub -- --web web`.
- W opisie zmiany piszemy, co sprawdzono na sprzęcie, a czego nie.

## Watra visual identity

Keep the existing logo paths and proportions in sync across both landing pages, the panels and icons. Design mobile first, with local fonts, light and dark themes and 44px touch targets. Check both languages at 320px.

Watra is in beta. The “Beta” badge (`.beta`) stands next to the logo, never inside it, on both landing pages, the hub, the controller panel and the shared button page. Remove it everywhere at once, together with the notices in both READMEs.
