# Plan

[English](roadmap.md) · [Watra](../README.pl.md)

## Zrobione (0.1)

- [x] Firmware ESP32-C6: USB, Wi-Fi, Bluetooth, temperatura układu, dioda RGB, 17 pinów, pomiar napięcia
- [x] Parowanie po kablu, szyfrowane sesje, ustawienia odporne na zanik zasilania
- [x] Hub z wyborem łącza i ponawianiem żądań
- [x] Panel i strona projektu po polsku i angielsku, symulator sterownika
- [x] Historia temperatury układu na sterowniku do 7 dni pracy
- [x] Podpisane aktualizacje przez hub i panel z powrotem do poprzedniego obrazu

## Dostęp bez huba

- [x] Panel WWW na sterowniku w sieci domowej: własny TCP, HTTP i mDNS, sesja Noise w przeglądarce
- [x] Dostęp z internetu przez Cloudflare Tunnel, zobacz [docs/tunnel.md](tunnel.md)
- [x] Aktywacja: wgrywanie z panelu na komputerze, własna sieć nowego sterownika ze stroną konfiguracji, zapis dopiero po sprawdzeniu sieci
- [x] PIN zamiast linku z kluczem, osobne hasło Bluetooth, wszystkie ustawienia i reset w panelu sterownika
- [ ] **Do rozważenia po zmianie zasad parowania:** dodawanie sterownika do huba przez sieć, bez kabla, lżejszym protokołem niż HTTP, ale nadal szyfrowanym. Sesja po UDP już jest, brakuje parowania za zgodą kogoś, kto zna PIN
- [ ] Bluetooth z iPhone'a, odłożony: Safari go nie obsługuje, więc potrzebna byłaby mała aplikacja. Na razie iPhone łączy się przez sieć
- [x] Przyciski z impulsem na wyjściu, potrzebne do bramy, i linki do jednego przycisku dla rodziny
- [ ] Jeszcze szybsze otwieranie bramy, zobacz niżej
- [x] Jeden przycisk w Apple Home, bez huba, zobacz [docs/apple-home.md](apple-home.md)

### Jak otwierać bramę jeszcze szybciej

Szyfrowana sesja potrzebuje dwóch wymian ze sterownikiem i to jest dolna granica także dla aplikacji. Zwykły POST bez sesji byłby o jedną krótszy, ale ktoś mógłby go nagrać i powtórzyć.

1. **Strona przycisku na ekranie głównym.** To już działa. Zostaje czas startu przeglądarki.
2. **Mała aplikacja na iPhone'a**, ten sam protokół skompilowany z `watra-proto`. Zysk to widżet, Siri i przycisk czynności bez otwierania strony, a przy bramie także Bluetooth bez zasięgu sieci. Koszt to konto deweloperskie Apple i druga aplikacja do utrzymania.
3. **Skrót w aplikacji Skróty** nie policzy naszej sesji, więc wymagałby słabszego wejścia. Odrzucone.

## Testy sprzętowe

Zaznaczenia dotyczą wcześniejszych prób, nie każdej wersji ani wszystkich płytek.

- [x] Połączenie Wi-Fi z prawdziwą siecią i sterowanie bez kabla.
- [x] Usypianie: budzenie co 5 minut i raport osobno przez USB, Wi-Fi i Bluetooth.
- [x] Panel sterownika w Chrome na macOS: po adresie IP, sterowanie i 50 pobrań bez błędu przy włączonym Bluetooth.
- [x] Aktywacja pustej płytki z panelu huba (13 s), błędne hasło sieci, PIN i blokada zgadywania przez Wi-Fi, reset z huba.
- [x] Pierwsza konfiguracja telefonem w sieci `Watra-xxxxxxxx` i logowanie PIN-em.
- [x] Sterowanie przez Bluetooth z Chrome na macOS.
- [ ] Czy strona konfiguracji otwiera się sama na Androidzie i iPhonie.
- [x] Światło diody RGB na GPIO15, włączane z panelu po zalogowaniu.
- [ ] Kolory diody w każdym stanie i mocne białe światło z panelu.
- [ ] Przycisk z prawdziwym przekaźnikiem: impuls, stan spoczynku po restarcie, link na iPhonie przez LTE.
- [ ] Reset przytrzymaniem BOOT.
- [ ] Bluetooth z telefonu z Androidem, razem z podłączonym hubem.
- [ ] Panel na prawdziwym telefonie, po nazwie `.local`.
- [x] Tunel z płytki: panel w Chrome przez internet, pięć restartów, 40 pobrań naraz z fałszywymi pakietami.
- [ ] Tunel z własną domeną, telefon przez LTE, doba ciągłej pracy, restart routera.
- [ ] Opóźnienia Wi-Fi przy kablu w komputerze. Gdy hub trzyma otwarty port USB, ping rośnie średnio z około 30 do 500 ms, bo ruch na USB zagłusza radio. Bez otwartego portu, na przykład na ładowarce, jest dobrze, także z włączonym Bluetooth. Do rozważenia: hub zamyka port sterownika, który działa samodzielnie.
- [ ] Rzeczywisty pobór prądu. Na razie jest tylko szacunek, potrzebny jest miernik.
- [x] Bluetooth między płytką a macOS: sterowanie, skan sieci i powrót po restarcie przy odciętym USB i Wi-Fi.

## Drobne poprawki z przeglądu kodu

- [ ] Po usunięciu z huba sterownik kończy sesję po 300 ms, a hub ponawia pytanie dopiero po 400 ms. Gdy zginie pierwsza odpowiedź, hub zgłosi błąd, choć usunięcie się udało.
- [ ] Reset przyciskiem BOOT w chwili zasypiania zadziała dopiero po obudzeniu, czyli do 5 minut później.
- [ ] Zmiana PIN-u w czasie, gdy inny telefon zmienia sieć, od razu przywraca starą sieć. Odpowiedź dla telefonu może wtedy zginąć, choć PIN się zmienił.
- [ ] Sprawdzić na płytce po rozdzieleniu praw: pierwszą konfigurację, hasło Bluetooth i tunel. Logowanie PIN-em działa.

## Następne

1. **Czujniki zewnętrzne**: DS18B20 (1-Wire), potem I²C (BME280, SHT4x). Dopiero to da temperaturę pokoju, bo czujnik w układzie mierzy sam układ.
2. **Pomiar na pinach w trybie oszczędzania.** Po wybudzeniu piny są wyłączone, więc teraz działa tylko temperatura układu.
3. **PWM** na pinach: ściemnianie i serwa.
4. **Trwała historia** pomiarów w hubie, teraz jest ostatnia godzina w pamięci.
5. **Automatyzacje**: „gdy X, to Y”, najpierw w hubie. Proste reguły później także w sterowniku, żeby działały bez huba.
6. **Dostęp z telefonu w domu**: TLS, konta użytkowników, dopiero potem nasłuch poza `127.0.0.1`.
7. **Hub na Linuksie** (np. Raspberry Pi): Bluetooth przez gniazdo HCI zamiast pomocnika macOS.
8. **Autostart** huba jako usługi systemowej.
9. **Kolejne płytki** z rodziny ESP32.

### Aktualizacja przez sieć

Aktualizuje hub albo telefon z PIN-em, zawsze po kliknięciu, tą samą zaszyfrowaną sesją co wszystko inne. Obraz jest podpisany kluczem właściciela, bo sam skradziony PIN nie może wystarczyć do wgrania obcego kodu. Serwera z aktualizacjami nie ma.

Gotowy bootloader nie cofa wersji, która się zawiesza, więc robi to sam firmware (`crates/watra-node/src/slots.rs`). Nowa wersja ma jeden start i 10 minut na potwierdzenie. Awaria przed pierwszą linią `main` wymaga kabla, dlatego wydanie podpisujemy dopiero po uruchomieniu na płytce.

- [x] Powrót do starej wersji. Sprawdzony na płytce w trzech przypadkach (awaria, zawieszenie, brak potwierdzenia): `tools/test-rollback.sh`
- [x] Ustawienia: nowa tożsamość tylko wtedy, gdy nic nie zapisano, żadnych zapisów w trakcie próby, format rośnie tylko na końcu. Na płytce sprawdzone, że wersja, która nie umie ich odczytać, niczego nie kasuje, a na próbie ustępuje starej
- [x] Wydanie: `tools/release.sh` buduje firmware z numerem, uruchamia go na płytce i dopiero wtedy podpisuje. Klucz jest w `~/.watra-release`, hasło do niego w pęku kluczy macOS. Wydanie 1 zrobione na płytce. Obejmuje wybrane modele z `firmware/boards.txt` lub wszystkie (`all`). [Aktualizacje z watra.cc](updates.md) wymagają jeszcze próby na sprzęcie. Z drugą płytką (NanoC6) sprawdzone tylko na atrapach
- [x] Sterownik: `Op::Update`, zapis do wolnego miejsca, jawne potwierdzenie. Na płytce: USB 50 s, Wi-Fi 60 s, Bluetooth 157 s, oba miejsca i powrót bez potwierdzenia: `tools/test-update.sh`
- [x] Hub: przycisk, postęp, wynik próby. Potwierdza sam, gdy wróci wszystko, co działało przedtem. Na płytce: z wydania 3 do 4 w 64 s, a gdy hub zniknął w trakcie próby, sterownik po 10 minutach sam wrócił z 5 do 4
- [x] Panel: wybór pliku w telefonie, wznawianie, ekran wersji na próbie. Na płytce: z wydania 4 do 5 przez Wi-Fi w Chrome, ze stroną przeładowaną w połowie, w niecałe 2 minuty. Na samym telefonie jeszcze nie

## Decyzje właściciela

- **Secure Boot i Flash Encryption.** Chronią klucze przed kimś, kto ma płytkę w ręku, ale są nieodwracalne i utrudniają naprawę. Propozycja: rozważyć włączenie po testach OTA i tylko na płytkach „produkcyjnych”.
