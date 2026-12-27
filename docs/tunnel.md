# Dostęp z internetu przez Cloudflare Tunnel

Stan: projekt. Kod czeka na dwie decyzje właściciela, opisane na końcu.

Sterownik sam łączy się z Cloudflare i przez to połączenie wystawia ten sam panel co w sieci domowej. Nie ma przekierowania portów, publicznego adresu ani żadnego urządzenia pomiędzy. Tunel jest jedynym świadomym wyjątkiem od zasady „żadnej chmury”: jest domyślnie wyłączony, a bez niego wszystko działa jak dotąd.

## Co już jest

Panel i jego szyfrowanie nie zmieniają się. Telefon otwiera `https://<domena>/#<klucz>` z tym samym kluczem co w linku lokalnym. Część adresu po `#` nie jest wysyłana do serwera, a `POST /packet` niesie zaszyfrowane pakiety Noise. Cloudflare widzi pliki strony, adresy i czas ruchu, ale nie widzi klucza, stanu ani poleceń.

## Jak działa tunel

Protokół nie ma publicznej specyfikacji. Poniższe wynika z kodu źródłowego `cloudflared` i z prób połączenia z serwerem w dniu 2026-12-27.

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

Kryptografia, którą już mamy (X25519 i ChaCha20-Poly1305), tu więc nie wystarczy.

## Nowe zależności

| Zależność | Do czego |
|---|---|
| `p256` | Wymiana kluczy ECDH i sprawdzenie podpisów ECDSA serwera |
| `aes-gcm` | Szyfrowanie rekordów TLS |

Obie są z rodziny RustCrypto, tak jak `chacha20poly1305` i `sha2`. To prymitywy, których z zasady nie piszemy sami. Gotowy stos TLS (`rustls`, `embedded-tls`) nie jest potrzebny: używamy jednego zestawu szyfrów i jednego wystawcy certyfikatu.

## Co piszemy sami

| Część | Zakres |
|---|---|
| `watra-net` | TCP jako klient, składanie segmentów poza kolejnością, zapytanie DNS o rekord A |
| `crates/watra-tunnel`: TLS | Klient TLS 1.3, tylko `TLS_AES_128_GCM_SHA256` i P-256, bez wznawiania sesji |
| `crates/watra-tunnel`: HTTP/2 | Strona serwera: ramki, kontrola przepływu, HPACK z kodem Huffmana |
| `crates/watra-tunnel`: RPC | Tylko wiadomości potrzebne do `registerConnection` i `unregisterConnection` |
| `watra-panel` | Oddzielenie odpowiedzi od HTTP/1.1, żeby te same pliki i pakiety szły obiema drogami |
| `watra-node`, hub | Zapis i usunięcie tokenu, stan tunelu |

Cała logika działa bez sprzętu, więc testujemy ją z prawdziwym Cloudflare najpierw w symulatorze.

## Pamięć i czas

- Flash: obraz zajmuje 1,10 z 2,03 MB.
- RAM: przy otwartym panelu zostaje 131 KB. Największy stały koszt tunelu to bufor na rekord TLS, do około 16,6 KB, bo rekord można odszyfrować dopiero w całości.
- Jedno połączenie z Cloudflare zamiast czterech, które utrzymuje `cloudflared`. Po zerwaniu łączymy się na nowo, z rosnącą przerwą.
- **Nieznane:** czas działań na P-256 na tym procesorze. Pętla główna nie może czekać, dlatego mierzymy to na płytce w pierwszym kroku. Jeśli to za długo, liczymy je w osobnym zadaniu albo w sprzętowym module ECC.

## Bezpieczeństwo

- **Certyfikat serwera sprawdzamy zawsze**, zanim wyślemy sekret tunelu: podpis zapisanego w firmwarze CA, nazwę `*.cftunnel.com` i podpis handshake'u. Bez zgodności zamykamy połączenie.
- Sterownik nie zna godziny, więc nie sprawdza dat ważności. Skutek: wycofanego certyfikatu nie rozpozna. Tak samo zmiana CA przez Cloudflare wymaga nowego firmware'u.
- Token leży we flashu tak jak hasło Wi-Fi: kto ma płytkę w ręku, może go odczytać. Sam token nie steruje bramą, ale pozwala podstawić pod domeną fałszywą stronę, dlatego po utracie płytki trzeba go unieważnić w Cloudflare.
- **Cloudflare może podmienić stronę**, a podmieniona strona mogłaby wykraść klucz z telefonu. Tego szyfrowanie pakietów nie zatrzyma. To cena za zwykłą przeglądarkę zamiast aplikacji.
- Panel staje się widoczny dla całego internetu. Pakiety bez klucza są odrzucane, ale każda próba kosztuje obliczenia, więc handshake'i trzeba ograniczyć w czasie. Dodatkową zaporą może być Cloudflare Access przed domeną.
- Protokół jest nieoficjalny. Cloudflare może go zmienić bez zapowiedzi, dlatego brama nie może mieć tunelu jako jedynego sposobu otwarcia.

## Kolejność

1. TLS 1.3 na komputerze: połączenie z prawdziwym serwerem, odrzucenie złego certyfikatu, złego podpisu i zmienionego rekordu. Pomiar P-256 i rozmiaru obrazu na płytce.
2. HTTP/2 i rejestracja tunelu z symulatora, panel otwarty przez domenę.
3. TCP jako klient i DNS w firmwarze, ponowne łączenie, token wpisywany w hubie.
4. Próba na płytce: telefon przez LTE, zerwane Wi-Fi, restart routera, doba ciągłej pracy.

## Decyzje właściciela

- **Zależności `p256` i `aes-gcm`.** Bez nich trzeba by pisać kryptografię samemu, a tego nie robimy.
- **Konto Cloudflare**: domena podpięta do Cloudflare i token tunelu utworzonego w panelu Zero Trust.
