# Plan

## Zrobione (0.1)

- [x] Firmware ESP32-C6: USB, Wi-Fi, Bluetooth, temperatura układu, dioda RGB, 17 pinów, pomiar napięcia
- [x] Parowanie po kablu, szyfrowane sesje, ustawienia odporne na zanik zasilania
- [x] Hub z wyborem łącza i ponawianiem żądań
- [x] Front-end i symulator sterownika

## Do sprawdzenia na sprzęcie

- [ ] Połączenie Wi-Fi z prawdziwą siecią. Skan i obsługa błędów działają na płytce, a stos IP sprawdzają testy.
- [ ] Bluetooth między płytką a macOS. Sprawdzają go dotąd tylko testy.

## Następne

1. **Aktualizacja przez sieć (OTA)** z podpisem i powrotem do poprzedniej wersji. Miejsce na dwa obrazy jest już w `partitions.csv`.
2. **Czujniki zewnętrzne**: DS18B20 (1-Wire), potem I²C (BME280, SHT4x). Dopiero to da temperaturę pokoju, bo czujnik w układzie mierzy sam układ.
3. **PWM** na pinach: ściemnianie i serwa.
4. **Trwała historia** pomiarów w hubie, teraz jest ostatnia godzina w pamięci.
5. **Automatyzacje**: „gdy X, to Y”, najpierw w hubie. Proste reguły później także w sterowniku, żeby działały bez huba.
6. **Dostęp z telefonu w domu**: TLS, konta użytkowników, dopiero potem nasłuch poza `127.0.0.1`.
7. **Hub na Linuksie** (np. Raspberry Pi): Bluetooth przez gniazdo HCI zamiast pomocnika macOS.
8. **Autostart** huba jako usługi systemowej.
9. **Kolejne płytki** z rodziny ESP32.

## Decyzje właściciela

- **Secure Boot i Flash Encryption.** Chronią klucze przed kimś, kto ma płytkę w ręku, ale są nieodwracalne i utrudniają naprawę. Propozycja: włączyć dopiero po OTA i tylko na płytkach „produkcyjnych”.
- **Uprawnienie `workflow`** dla tokenu GitHuba, jeśli `tools/check.sh` ma działać w GitHub Actions.
