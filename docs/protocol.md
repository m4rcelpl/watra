# Protokół Watra

## Warstwy

| Warstwa | USB | Wi-Fi | Bluetooth |
|---|---|---|---|
| Ramka | COBS, zero na końcu | datagram UDP, port 40404 | kawałki w GATT z bajtem kolejności |
| Pakiet | `HELLO`, `ANSWER`, `DATA`, a na USB także parowanie | to samo | to samo |
| Sesja | ChaCha20-Poly1305, licznik, okno 64 pakietów | to samo | to samo |
| Wiadomość | żądanie, odpowiedź, stan, ping | to samo | to samo |

Największy pakiet ma 1200 bajtów, więc mieści się w jednym datagramie.

## Parowanie

Sterownik przy pierwszym starcie losuje klucz X25519. Po kablu hub odczytuje klucz publiczny sterownika i wysyła mu swój. Sterownik zapamiętuje jeden hub i odmawia następnym, dopóki nie zostanie wyczyszczony. Przez radio parowanie nie istnieje.

Niesparowany sterownik nie rozgłasza się przez Bluetooth i nie odpowiada na nic przez Wi-Fi.

## Handshake

`Noise_KK_25519_ChaChaPoly_SHA256`, sprawdzony oficjalnym wektorem testowym. Obie strony znają swoje klucze, więc obie są uwierzytelnione, a klucze sesji są jednorazowe (forward secrecy).

- Prolog zawiera rodzaj łącza, więc nagrania z Wi-Fi nie da się użyć na Bluetooth.
- Pierwsza wiadomość niesie rosnący znacznik czasu. Powtórzona jest odrzucana.
- Nowa sesja zastępuje starą dopiero po pierwszym poprawnym pakiecie danych.
- Hub odnawia sesję co 30 minut.

## Redundancja

Każde działające łącze ma stale własną sesję i ping co 2 sekundy. Hub wybiera kolejno USB, Wi-Fi, Bluetooth. Gdy odpowiedź nie przyjdzie w 400 ms, to samo żądanie idzie następnym łączem.

Żądania mają rosnące numery. Sterownik wykonuje każdy numer raz, na powtórzenie odsyła zapamiętaną odpowiedź, a starszych numerów odmawia. Dlatego napastnik nie może przytrzymać polecenia i wypuścić go później.

Stan sterownik wysyła wszystkimi żywymi łączami naraz. Hub bierze pierwszą kopię.

## Oszczędzanie energii

Włącza je encja `power_save`, o tym samym numerze na każdej płytce. Ustawienie zostaje w pamięci sterownika.

- Sterownik śpi 5 minut, potem startuje od nowa i czeka na huba na wszystkich łączach naraz.
- Zasypia 3 s po raporcie, 15 s po poleceniu użytkownika, a gdy huba nie ma, po 30 s.
- Przed snem wysyła `SLEEP` z liczbą sekund i powtarza go, bo radio gubi pakiety. Od tej chwili niczego nie przyjmuje.
- Hub odmawia poleceń dla śpiącego sterownika. Wyjątkiem jest samo oszczędzanie energii: tę zmianę hub pamięta i przekazuje przy wybudzeniu.
- Czuwanie przedłużają tylko nowe, uwierzytelnione żądania huba, więc powtórzone lub fałszywe pakiety nie rozładują w ten sposób baterii.

## Encje

Sterownik sam opisuje, co potrafi: lista encji z numerem, rodzajem (czujnik, wejście, światło, pin, przełącznik), jednostką i nazwą. Hub i front-end nie znają konkretnych płytek.

## Model zagrożeń

| Zagrożenie | Ochrona |
|---|---|
| Podsłuch Wi-Fi, Bluetooth lub kabla | Szyfrowanie całej treści |
| Podszycie się pod hub lub sterownik | Wzajemne uwierzytelnienie kluczami z parowania |
| Powtórzenie lub opóźnienie pakietu | Okno liczników, znacznik czasu, numery żądań |
| Fałszywy punkt dostępowy | Co najmniej WPA2, a protokół i tak nie ufa sieci |
| Zajęcie jedynego połączenia Bluetooth | Rozłączenie po 15 s bez sesji Watra |
| Złośliwa strona w przeglądarce | Tylko `127.0.0.1`, kontrola `Host` i `Origin`, ciasteczko `HttpOnly` i `SameSite=Strict`, ścisłe CSP |

### Czego jeszcze nie chronimy

- **Dostęp fizyczny do płytki.** Kto ma kabel, może odczytać flash z kluczem i hasłem Wi-Fi albo wgrać inny firmware. Rozwiązaniem jest Secure Boot i Flash Encryption, ale palą one eFuse'y nieodwracalnie, więc czekają na decyzję.
- **Zagłuszanie radia** i zalewanie pakietami. Zostaje wtedy kabel.
- **Rozładowanie baterii.** Kto zagłusza radio, sprawi, że sterownik będzie po każdym wybudzeniu szukał huba przez 30 s zamiast kilku.
- **WPA3.** Sterownik radiowy go nie obsługuje, sieć musi pozwalać na WPA2.
- **Konto użytkownika na komputerze z hubem.** Kto je przejmie, ma klucze z `~/.watra`. Inny program na tym samym komputerze, który wystawi stronę na `127.0.0.1`, może też dostać ciasteczko sesji, bo ciasteczka nie rozróżniają portów.
