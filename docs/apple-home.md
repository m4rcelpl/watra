# Apple Home (prototyp)

`crates/watra-hap` to jeden przełącznik dla aplikacji Dom, w protokole HomeKit Accessory Protocol (HAP) przez Wi-Fi. Napisaliśmy go sami, bez chmury i bez certyfikatu Apple. **Firmware go jeszcze nie używa.** Prototyp miał pokazać, czy iPhone w ogóle przyjmie takie urządzenie. Przyjął: 28 grudnia 2026 prawdziwy iPhone sparował się z programem na Macu, po ostrzeżeniu o braku certyfikatu, i przełączał go w obie strony. Na płytce nic jeszcze nie sprawdzono.

## Jak spróbować bez płytki

Na Macu w tej samej sieci co iPhone:

```sh
cargo run --release -p watra-hap --example apple-home -- 482-19-375 ~/apple-home.bin "Watra test"
```

1. Podaj własny kod w tym samym układzie. Oczywiste, jak `123-45-678`, są odrzucane.
2. Jeśli macOS zapyta o połączenia przychodzące, zezwól.
3. Na iPhonie: **Dom → + → Dodaj akcesorium → Więcej opcji → Watra test**. Zaakceptuj ostrzeżenie o braku certyfikatu i wpisz kod.
4. Dotknij przełącznika. Program wypisze `WŁĄCZONY` albo `wyłączony`.

Dodatkowa liczba na końcu, na przykład `500`, robi z niego przycisk z impulsem 500 ms, jak do bramy. Plik zawiera klucze: dzięki niemu parowanie przetrwa restart programu. Program kończy `Ctrl+C`. Na koniec usuń akcesorium w aplikacji Dom i skasuj plik.

## Bezpieczeństwo

- To osobna droga obok sesji Watra, bo o protokole decyduje Apple. Też jest szyfrowana i obie strony udowadniają, kim są (SRP-6a, Ed25519, X25519, ChaCha20-Poly1305).
- Paruje się tylko pierwszy telefon i tylko z kodem. Potem to on dopuszcza domowników i huby domowe, najwyżej 16 razem. Usunięcie ostatniego właściciela zwalnia urządzenie.
- Po 100 błędnych kodach parowanie zamyka się do restartu. Tyle dopuszcza Apple.
- Kto jest w domu w Apple Home, używa przełącznika bez PIN-u Watry. Zwykły przełącznik może też włączyć głosem ktoś stojący przy HomePodzie.
- Inaczej niż w pozostałych częściach systemu, odmowa jest jawna. Wymaga tego protokół.
- Spóźniony zapis odrzucamy tylko wtedy, gdy iPhone sam nada mu termin (`/prepare`). Przed podłączeniem bramy trzeba to wymusić, bo inaczej naciśnięcie zatrzymane w złej sieci może zadziałać później.

## Czego brakuje do płytki

- Drugiego portu TCP z połączeniami, które trwają całe dni, i ogłaszania usługi w mDNS. To samo robi gałąź z Home Assistantem, więc najpierw ona powinna trafić do `main`.
- Zapisu parowań w ustawieniach sterownika i połączenia z przyciskami z panelu.
- Kodu i kodu QR w panelu, z możliwością wyłączenia.
- Pomiarów na C6: czasu parowania, pamięci i rozmiaru. Obliczenia są podzielone na małe kroki, żeby nie wstrzymywały przekaźników.
