# Watra (beta)

[English](README.md) · **Polski**

Włącz światło, otwórz bramę krótkim impulsem lub udostępnij sąsiadowi jeden przycisk. Watra działa na ESP32-C6 i udostępnia własny panel w domowej sieci Wi-Fi. Po konfiguracji nie potrzebujesz konta, internetu ani włączonego komputera.

> [!IMPORTANT]
> **Watra jest w fazie beta.** Funkcje, ustawienia i protokół mogą się jeszcze zmieniać między wydaniami, a części konfiguracji [nie sprawdzono na sprzęcie](docs/roadmap.pl.md). Zawsze zachowaj inny sposób otwierania bramy lub drzwi. Coś nie działa? [Zgłoś problem](https://github.com/m4rcelpl/watra/issues), a [lukę w zabezpieczeniach zgłoś prywatnie](SECURITY.md).

[Instalacja na płytce](docs/guide.pl.md) · [Ograniczenia bezpieczeństwa](docs/protocol.md#czego-jeszcze-nie-chronimy) · [Współpraca](CONTRIBUTING.md)

## Wypróbuj bez płytki

Na macOS lub Linuksie zainstaluj Rust przez rustup i upewnij się, że masz `gzip`. W katalogu repozytorium uruchom

```sh
rustup target add wasm32-unknown-unknown
cargo run --locked -p watra-sim -- /tmp/watra-demo.sock Demo
```

Otwórz [panel symulatora](http://127.0.0.1:8480). Wybierz sieć **Symulowana**, wpisz testowe hasło `symulacja` i ustal tymczasowy PIN. Przyciskiem **PL** lub **EN** zmienisz język. Zakończ przez Ctrl+C. Ustawienia znikną po zatrzymaniu symulatora.

## Od czego zacząć

| Cel | Instrukcja |
| --- | --- |
| Instalacja na ESP32-C6 lub M5Stack NanoC6 | [Wgrywanie przez USB i pierwsza konfiguracja](docs/guide.pl.md#start) |
| Sterowanie przekaźnikiem lub udostępnienie przycisku | [Przyciski i linki dla rodziny](docs/guide.pl.md#przyciski-i-linki-dla-rodziny) |
| Obsługa wielu płytek na komputerze | [Opcjonalny hub](docs/guide.pl.md#hub) z USB, Wi-Fi i Bluetooth |
| Jeden przycisk w aplikacji Dom | [Apple Home](docs/apple-home.md) przez Wi-Fi, bez certyfikatu Apple |
| Sterowanie poza domem | [Cloudflare Tunnel](docs/tunnel.md), domyślnie wyłączony |

**Stan zabezpieczeń.** Watra nie przeszła niezależnego audytu. Polecenia są szyfrowane, ale lokalna strona panelu jest dostarczana przez HTTP. Korzystaj z zaufanej sieci.

## Aktualizacja sterownika

W panelu sterownika otwórz **Ustawienia → Aktualizacja**. Wybierz **Sprawdź teraz** lub włącz codzienne sprawdzanie na watra.cc. Domyślnie sterownik nie sprawdza aktualizacji w internecie. Po wybraniu **Pobierz i zainstaluj** zostaw stronę otwartą do końca próby. Restart wyłączy wyjścia. Bez internetu możesz wybrać plik wydania albo użyć huba. [Przygotowanie i publikacja wydań](docs/updates.md).

## Jak działa Watra

[Firmware](firmware/) i [symulator](crates/watra-sim/) korzystają z tej samej [logiki sterownika](crates/watra-node/) w Ruście. [Hub](hub/) i płytka udostępniają [wspólny interfejs](web/). Panel płytki obsługuje [protokół Watry](docs/protocol.md) przez WebAssembly.

Na macOS uruchom `tools/build-dist.sh` w katalogu projektu. W `dist/` znajdziesz program **Watra Flash**, hub `watra` i pomocnika Bluetooth. Do pierwszej instalacji wybierz w Watra Flash plik `dist/firmware/<model>.elf` odpowiedni dla swojej płytki. Skrypt nie łączy się z płytką.

[Plan i testy sprzętowe](docs/roadmap.pl.md) · [Zależności](THIRD_PARTY.md) · [Użycie komercyjne](COMMERCIAL.md) · [Nazwa i logo](TRADEMARKS.md)

Watrę stworzył Marcel Garbarczyk (Babui). Kod i przykłady są dostępne na [BSD-3-Clause](LICENSE.md), a dokumentacja na [CC BY 4.0](DOCUMENTATION-LICENSE.md).
