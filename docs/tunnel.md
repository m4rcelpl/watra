# Dostęp z internetu przez Cloudflare Tunnel

[English](tunnel.en.md) · [Instrukcja](guide.pl.md)

Sterownik sam łączy się z Cloudflare i przez to połączenie wystawia ten sam panel co w sieci domowej. Nie ma przekierowania portów, publicznego adresu ani żadnego urządzenia pomiędzy. Tunel jest jedynym świadomym wyjątkiem od zasady „żadnej chmury”: jest domyślnie wyłączony, a bez niego wszystko działa jak dotąd.

To nieoficjalny klient, niezwiązany z firmą Cloudflare. Może przestać działać, gdy Cloudflare coś zmieni. Korzystasz z własnego konta i obowiązują Cię warunki Cloudflare. Zobacz [THIRD_PARTY.md](../THIRD_PARTY.md).

## Co już jest

Panel i jego szyfrowanie nie zmieniają się. Telefon otwiera `https://<domena>/` i loguje się tym samym PIN-em co w domu. PIN nie jest wysyłany, a `POST /packet` niesie zaszyfrowane pakiety. Cloudflare widzi pliki strony, adresy i czas ruchu, ale nie widzi PIN-u, klucza, stanu ani poleceń.

## Jak działa tunel

Protokół nie ma publicznej specyfikacji. Poniższe wynika z kodu źródłowego `cloudflared` i z prób z prawdziwym serwerem w dniu 2026-12-27.

1. DNS: adres `region1.v2.argotunnel.com`, zapasowo `region2`. Port 7844.
2. TCP i TLS 1.3 z nazwą serwera `h2.cftunnel.com`.
3. HTTP/2 z odwróconymi rolami: to sterownik jest serwerem HTTP/2 na połączeniu, które sam otworzył.
4. Cloudflare otwiera strumień z nagłówkiem `cf-cloudflared-proxy-connection-upgrade: control-stream`. Płynie nim Cap'n Proto RPC. Sterownik wywołuje `registerConnection` z numerem konta, sekretem i identyfikatorem tunelu.
5. Każde żądanie z internetu to nowy strumień. Nagłówki odpowiedzi idą zakodowane w `cf-cloudflared-response-headers`.
6. Strumień z `update-configuration` niesie reguły z panelu Cloudflare. Sterownik potwierdza ich wersję i je ignoruje, bo ma do podania tylko jedną stronę.

Token tunelu to base64 z JSON-em: konto (`a`), sekret (`s`) i identyfikator (`t`).

### Co przyjmuje serwer

| Próba | Wynik |
|---|---|
| TLS 1.3, AES-128-GCM, P-256 | działa |
| TLS 1.3, X25519MLKEM768 | działa |
| Samo X25519 | odrzucone |
| ChaCha20-Poly1305 | odrzucone |
| TLS 1.2 | odrzucone |
| Podpis RSA serwera | odrzucone |

Certyfikat serwera ma klucz P-256 i jest podpisany bezpośrednio przez „CloudFlare Origin SSL ECC Certificate Authority”, które `cloudflared` ma wbudowane (ważne do 2029-08-15).

Kryptografia protokołu Watra (X25519 i ChaCha20-Poly1305) tu więc nie wystarcza.

Dlatego doszły `p256` (wymiana kluczy i podpisy) i `aes-gcm` (rekordy TLS), z tej samej rodziny RustCrypto co dotychczasowe. Gotowy stos TLS nie jest potrzebny: używamy jednego zestawu szyfrów i jednego wystawcy certyfikatu.

## Z czego się składa

| Część | Zakres |
|---|---|
| `watra-net`: `dial`, `dns` | Adres serwera, droga do niego i połączenie TCP otwierane przez sterownik |
| `watra-tunnel`: `tls`, `cert` | Klient TLS 1.3 bez wznawiania sesji, sprawdzenie certyfikatu |
| `watra-tunnel`: `h2`, `hpack` | Strona serwera HTTP/2 |
| `watra-tunnel`: `rpc` | Dwie wiadomości Cap'n Proto: rejestracja i jej potwierdzenie |
| `watra-panel`: `tunnel` | Te same pliki i pakiety co w sieci domowej |

Cała logika działa bez sprzętu, więc symulator łączy się z prawdziwym Cloudflare tak samo jak płytka.

Tunel działa tylko wtedy, gdy ustawiono PIN. Jedno połączenie zamiast czterech, które utrzymuje `cloudflared`. Po zerwaniu próbujemy od nowa, z przerwą od 2 do 60 s. Sterownik zawsze przedstawia się tym samym numerem, żeby po restarcie nowe połączenie zastąpiło stare.

## Wcześniejsze pomiary na płytce

Wyniki sprzed dodania angielskiej wersji panelu.

| Co | Wynik |
|---|---|
| Obliczenia przy łączeniu | 4 kroki po około 70 ms, pomiędzy nimi działa reszta |
| Od startu do działającego tunelu | 7 do 11 s |
| Pierwsze otwarcie panelu | 5 do 10 s |
| Następne otwarcie | 1,6 s |
| Polecenie | zwykle 130 do 270 ms, czasem ponad pół sekundy |
| Najmniej wolnej pamięci pod obciążeniem | 106 KB |
| Obraz | 60% miejsca |

Mierzone przy połączonym Bluetooth, który dzieli radio z Wi-Fi. Bez niego pobieranie jest kilka razy szybsze.

### Czas otwierania

Najdłużej trwało nie szyfrowanie, tylko kolejka: strona, potem jej pliki, potem kilka pytań do sterownika, jedno po drugim. Teraz:

- Pliki mają w adresie numer wersji i trzyma je telefon. Następne otwarcie nie pobiera ich wcale.
- Przeglądarka wie o wszystkich plikach od razu, więc pobiera je naraz.
- Od otwarcia do gotowości są dwie wymiany ze sterownikiem: handshake i stan. Naciśnięcie na stronie przycisku czeka tylko na handshake.
- Panel dopytuje o ustawienia i historię dopiero potem.

Mierzone 2026-12-27 na symulatorze za prawdziwym tunelem Cloudflare, mediana z trzech prób. Płytka jest wolniejsza od komputera, więc na niej liczby są większe.

| Co | Przedtem | Teraz |
|---|---|---|
| Panel, pierwszy raz | 994 ms | 685 ms |
| Panel, następny raz | 969 ms | 403 ms |
| Strona przycisku, następny raz | nie było | 309 ms |
| Otwarcie i naciśnięcie z potwierdzeniem | nie było | 339 ms |

## Bezpieczeństwo

- **Certyfikat serwera sprawdzamy zawsze**, zanim wyślemy sekret tunelu: podpis zapisanego w firmwarze CA, nazwę `*.cftunnel.com` i podpis handshake'u. Bez zgodności zamykamy połączenie.
- Sterownik nie zna godziny, więc nie sprawdza dat ważności. Skutek: wycofanego certyfikatu nie rozpozna. Tak samo zmiana CA przez Cloudflare wymaga nowego firmware'u.
- Token podaje hub albo zalogowany telefon przez szyfrowaną sesję. Hub go nie zapisuje. Na płytce leży we flashu tak jak hasło Wi-Fi: kto ma płytkę w ręku, może go odczytać. Sam token nie steruje bramą, ale pozwala podstawić pod domeną fałszywą stronę, dlatego po utracie płytki trzeba go unieważnić w Cloudflare.
- **Cloudflare może podmienić stronę**, a podmieniona strona mogłaby wykraść PIN lub klucz z telefonu. Tego szyfrowanie pakietów nie zatrzyma. To cena za zwykłą przeglądarkę zamiast aplikacji.
- Panel staje się widoczny dla całego internetu. Pakiety bez klucza są odrzucane, a po pięciu błędnych PIN-ach logowanie z internetu zamyka się na coraz dłużej. Każda próba kosztuje obliczenia, więc sterownik przyjmuje z internetu najwyżej cztery na sekundę, a sieć domowa ma osobny limit. Kto zalewa panel, może więc utrudnić logowanie z internetu, ale nie z domu. Dodatkową zaporą może być Cloudflare Access przed domeną.
- Z jednego żądania sterownik przyjmuje najwyżej 1536 bajtów treści i wartości nagłówków do 128 bajtów, a niedokończonych żądań pamięta najwyżej 8. Najstarsze ustępują miejsca nowym, a gdy brakuje miejsca, także te, których odpowiedzi nikt nie odbiera. Żądanie z nagłówkami ponad 64 KB odrzuca, nie zrywając tunelu. Z TCP czyta dopiero wtedy, gdy przetworzy to, co już ma, więc obcy z internetu nie zapełni mu pamięci.
- Hub pokazuje jako główny adres domowy. Domenę podaje osobno, bez kodu QR: wpisana z błędem mogłaby należeć do kogoś, kto czeka na PIN.
- Protokół jest nieoficjalny. Cloudflare może go zmienić bez zapowiedzi, dlatego brama nie może mieć tunelu jako jedynego sposobu otwarcia.

## Próba bez konta

Cloudflare daje tymczasowe tunele bez rejestracji, pod losową nazwą w `trycloudflare.com` i bez gwarancji działania. `POST https://api.trycloudflare.com/tunnel` zwraca konto, sekret i numer. Złożone w JSON `{"a": konto, "s": sekret, "t": numer}` i zakodowane w base64 dają token, który przyjmie hub.
