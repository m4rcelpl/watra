# Protokół Watra

[English](protocol.en.md) · [Instrukcja](guide.pl.md)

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

Przez Bluetooth sterownik rozgłasza się tylko wtedy, gdy ma huba albo hasło Bluetooth. Przez UDP odpowiada tylko swojemu hubowi.

## Handshake

`Noise_KK_25519_ChaChaPoly_SHA256`, sprawdzony wektorem testowym z projektu cacophony. Obie strony znają swoje klucze, więc obie są uwierzytelnione, a klucze sesji są jednorazowe (forward secrecy).

- Prolog zawiera rodzaj łącza, więc nagrania z Wi-Fi nie da się użyć na Bluetooth.
- Pierwsza wiadomość niesie rosnący znacznik czasu. Powtórzona jest odrzucana.
- Nowa sesja zastępuje starą dopiero po pierwszym poprawnym pakiecie danych.
- Hub odnawia sesję co 30 minut.
- Fałszywa odpowiedź na handshake niczego nie przerywa: hub czeka dalej na prawdziwą.

## Redundancja

Każde działające łącze ma stale własną sesję i ping co 2 sekundy. Hub wybiera kolejno USB, Wi-Fi, Bluetooth. Gdy odpowiedź nie przyjdzie w 400 ms, to samo żądanie idzie następnym łączem.

Żądania mają rosnące numery. Sterownik wykonuje każdy numer raz, na powtórzenie odsyła zapamiętaną odpowiedź, a starszych numerów odmawia.

Numer żądania to czas huba w milisekundach, z tego samego zegara co znacznik w `HELLO`. Sterownik zna więc wiek każdego żądania i po 6 s odpowiada `stale`, zamiast je wykonać. Dlatego napastnik nie może przytrzymać polecenia i wypuścić go później, nawet gdy przepuszcza pingi, a zatrzymuje tylko polecenie. Kto opóźni też samo `HELLO`, zyska najwyżej tyle, ile hub czeka na odpowiedź, czyli do 10 s. Zegar huba nigdy się nie cofa, także gdy ktoś przestawi czas w komputerze. Polecenie, które czekało w hubie ponad 3 s na wolne łącze, w ogóle nie wychodzi.

Stan sterownik wysyła wszystkimi żywymi łączami naraz. Hub bierze pierwszą kopię.

Awaria jednego łącza przy starcie nie zatrzymuje pozostałych:

- Gdy radio sterownika nie uruchomi się, sterownik restartuje się raz, a potem działa bez tego radia. Następną próbę robi po minucie, a po każdej nieudanej czeka dwa razy dłużej, najwyżej 17 godzin. Każda nieudana próba to restart, który wyłącza wyjścia. Odłączenie zasilania kasuje to oczekiwanie.
- Bluetooth uruchamia się dopiero wtedy, gdy ktoś go używa: po sparowaniu z hubem albo po ustawieniu hasła Bluetooth.
- Klucze nie zależą od radia. Przy każdym starcie sterownik pobiera losowe ziarno z szumu przetwornika ADC i z niego wylicza kolejne klucze (HKDF).
- Nowa wersja firmware'u na próbie nie omija radia, które wcześniej działało. Jego awaria kończy próbę powrotem do starej wersji.
- Hub działa bez sieci i co 10 s próbuje ją otworzyć.

## Oszczędzanie energii

Włącza je encja `power_save`, o tym samym numerze na każdej płytce. Ustawienie zostaje w pamięci sterownika.

- Po 5 minutach sterownik czeka na huba na wszystkich łączach naraz. W międzyczasie budzi się na pomiar co minutę, bez uruchamiania radia.
- Zasypia 3 s po raporcie, 15 s po poleceniu użytkownika, a gdy huba nie ma, po 30 s.
- Przed snem wysyła `SLEEP` z liczbą sekund i powtarza go, bo radio gubi pakiety. Od tej chwili niczego nie przyjmuje.
- Hub odmawia poleceń dla śpiącego sterownika. Wyjątkiem jest samo oszczędzanie energii: tę zmianę hub pamięta i przekazuje przy wybudzeniu.
- Czuwanie przedłużają nowe, uwierzytelnione żądania huba lub panelu, więc powtórzone lub fałszywe pakiety nie rozładują w ten sposób baterii.

## Telefon bez huba

Sterownik z PIN-em podaje własną stronę na porcie 80, pod adresem IP i nazwą `watra-<id>.local`. Telefon wysyła te same zaszyfrowane pakiety przez `POST /packet`, grupowo przez `POST /packets` w sieci lokalnej albo przez Bluetooth. HTTP widzi tylko szyfrogram. Kryptografia w przeglądarce to `watra-proto` skompilowane do WebAssembly.

### Logowanie

PIN zamienia się raz na klucz telefonu. Służy do tego SPAKE2 (RFC 9382, P-256, sprawdzony wektorem z RFC): obie strony dowodzą, że znają hasło, ale go nie wysyłają. Kto nagra logowanie, nie sprawdzi na nim żadnego hasła. Kto podszywa się pod jedną ze stron, sprawdzi najwyżej jedno na próbę.

| Pakiet | Treść |
|---|---|
| `ASK`, `ABOUT` | Pytanie, kto to, i odpowiedź: identyfikator i czy sterownik jest nowy |
| `LOGIN`, `LOGIN_ANSWER` | Punkty SPAKE2 obu stron |
| `LOGIN_PROOF` | Dowód telefonu i jego nowy klucz publiczny, zaszyfrowany |
| `LOGIN_DONE` | Dowód sterownika i jego klucz publiczny |
| `LOGIN_REFUSED` | Złe hasło i liczba sekund do następnej próby |
| `PHONE_HELLO` | Handshake jak u huba, ze skrótem klucza telefonu i prologiem `watra3/h` |

- Sterownik pamięta do 7 telefonów z PIN-em i do 7 z hasłem Bluetooth. Następny wypiera najstarszy razem z jego sesją. Zmiana PIN-u usuwa wszystkie poza tym, który ją zrobił, a zmiana hasła Bluetooth wszystkie, które się nim zalogowały. Usunięty telefon nie dokończy też zmiany sieci, którą zaczął.
- Zmiana PIN-u lub hasła Bluetooth, parowanie i koniec pierwszej konfiguracji unieważniają wszystkie rozpoczęte logowania.
- Sieć domowa, internet i Bluetooth mają osobne liczniki błędnych prób. Po piątej błędnej próbie zaczyna się przerwa, która rośnie od 30 s do godziny. Obcy z internetu nie zablokuje więc logowania w domu. Liczniki przetrwają sen i restart, a zeruje je tylko udane logowanie albo odłączenie zasilania.
- Hasło ma co najmniej 6 znaków, w tym 4 różne, i nie jest rzędem kolejnych znaków ani częstym wzorem. Tę samą regułę ma strona, żeby powiedzieć o tym od razu.
- **Klucz powstały bez HTTPS działa tylko w domu.** Strona w sieci domowej idzie zwykłym HTTP, więc klucz telefonu zalogowanego w niej i klucz linku utworzonego dla niej mógłby wykraść ktoś w tej sieci. Sterownik je oznacza i z internetu ani przez Bluetooth ich nie przyjmuje. Klucze sprzed tej zmiany nie mają oznaczenia i działają jak dotąd.
- Przez Bluetooth obowiązuje osobne hasło. Bez niego telefony nie mają tam wstępu. Samo hasło Bluetooth pozwala tylko oglądać stan i sterować, i tylko przez Bluetooth. Telefon z PIN-em ma pełne prawa na każdym łączu.
- Nowe hasło idzie do sterownika w zaszyfrowanej sesji, bo to on odrzuca zbyt proste. Trzyma potem tylko weryfikatory, nie same hasła. PIN-u o 6 znakach nie obroni to przed kimś, kto odczyta flash.

### Sesja telefonu

- Zamiast znacznika czasu, bo zegary telefonów się różnią: powtórzone `HELLO` nie staje się sesją, numery żądań w sesji muszą rosnąć, a sesja bez ruchu wygasa po 10 s, licząc od handshake'u. Przy każdym pakiecie sterownik sprawdza też, czy nadal zna klucz tego telefonu. Polecenie przytrzymane przez napastnika jest potem bezużyteczne.
- Sesja działa tylko tam, gdzie się zaczęła: w domu, z internetu albo przez Bluetooth.
- Telefon z PIN-em może wszystko poza tym, co odcięłoby właściciela: nie usunie sieci ani PIN-u i nie włączy usypiania.
- `POST /packet` i `POST /packets` przyjmują pakiety tylko od własnej strony: obcy `Origin` albo `Host` dostaje `403`, więc strona otwarta w tej samej przeglądarce nie użyje jej jako pośrednika.
- Odrzucony pakiet dostaje `403` bez wyjaśnienia. Milczenie nic by nie dało, bo HTTP i tak zdradza, że sterownik istnieje.
- Otwarty panel przedłuża czuwanie sterownika w trybie oszczędzania.

Pliki strony są spakowane. Strona wymienia je z numerem wersji w adresie, więc przeglądarka zapamiętuje je na stałe i pyta tylko o samą stronę. Przez HTTPS telefon trzyma kopię całości i otwiera ją od razu, a nową wersję pobiera w tle na następny raz. Własny TCP przyjmuje do 8 połączeń, a na całe żądanie czeka najwyżej 5 s. Wysyła pliki prosto z flasha i odrzuca segmenty poza kolejnością. O zgubionych segmentach dowiaduje się z SACK.

Ten sam panel może wychodzić do internetu przez Cloudflare Tunnel, opisany w [tunnel.md](tunnel.md). Pakiety i sesje są identyczne. Token idzie w żądaniu `Tunnel`, a sterownik nigdy go nie odsyła.

## Przyciski i linki

Właściciel nadaje pinowi nazwę i tak powstaje nowa encja: przełącznik albo przycisk z impulsem. Mieszka w sterowniku, najwyżej 6 naraz.

| Żądanie | Treść |
|---|---|
| `Control` (20) | `[numer][pin][odwrócony][impuls u16 ms][nazwa]` dodaje (numer 0) albo zmienia, sam `[numer]` usuwa razem z linkami |
| `Share` (21) | `[klucz publiczny][numer][nazwa]` dodaje link, z bajtem `1` na końcu tylko do użytku w domu, `[identyfikator klucza, 4 bajty]` go cofa |
| `Controls` (22) | Lista przycisków i linków, bez kluczy |

- Impuls liczy sterownik, od 0,1 do 10 s. Naciśnięcie w trakcie impulsu go nie wydłuża. Zmiana przycisku, restart i sen wyłączają wyjście.
- Pinu, który należy do przycisku, nie da się ustawić z pominięciem przycisku. Pin istniejącego przycisku jest stały, więc link nie zacznie nagle sterować czymś innym. Numery usuniętych przycisków nie wracają od razu z tego samego powodu.
- Przycisk przyjmuje wartość 2, a przełącznik 0 i 1. Strona, która nie wie jeszcze o zmianie jednego w drugie, dostaje odmowę, zamiast zostawić włączony przekaźnik.

### Spóźnione naciśnięcie

Brama nie może ruszyć minutę po naciśnięciu. `Set` niesie więc dla przycisku termin według zegara sterownika, najwyżej 6 s do przodu. Zegar zaczyna się po każdym starcie w losowym miejscu, a telefon poznaje go z odpowiedzi na handshake i z każdego stanu, a oba są uwierzytelnione. Po terminie, bez terminu albo z terminem sprzed restartu sterownik odpowiada `stale` i nic nie robi. Strona mówi wtedy, czy polecenia nie wysłano, czy tylko nie ma potwierdzenia. Sama ponawia tylko do chwili wysłania. Odmowa HTTP niczego nie dowodzi, bo może ją podstawić każdy po drodze. Schowanie strony unieważnia naciśnięcie.

### Link

Link to adres `/przycisk#…`. Część po `#` nie wychodzi z przeglądarki. Zawiera nowy klucz prywatny tylko dla tego linku, klucz publiczny sterownika, numer, rodzaj i nazwę przycisku. Sterownik zapisuje wyłącznie klucz publiczny, więc drugi raz tego samego linku nie pokaże nikt. Linków jest najwyżej 12.

- Klucz z linku może trzy rzeczy: opis i stan swojego przycisku oraz jego naciśnięcie. Opis nie zawiera nazwy, modelu, wersji ani adresu sterownika. Reszta jest zamknięta z góry, także żądania, które dopiero powstaną.
- Cofnięcie działa od razu, także na otwartą stronę, i usuwa klucz z flasha. Gdy zapis się nie uda, link zostaje na liście, a panel zgłasza błąd.
- Link do internetu powstaje tylko w panelu otwartym przez tę domenę. Wpisana z błędem należy do kogoś obcego, kto odczytałby klucz.
- Zmiana PIN-u nie cofa linków. Panel to mówi i pokazuje ich listę.

### Apple Home

`Apple` (24) wybiera przycisk, który sterownik pokaże w aplikacji Dom: `[numer]` włącza, `[0]` wyłącza, brak treści tylko pyta. Odpowiedź to `[numer albo 0][ile telefonów i hubów][kod][treść kodu QR]`, a kod i treść są puste, gdy pierwszy telefon już się sparował. Każde włączenie daje nowy kod i usuwa poprzednie parowania. Prawo do tego ma tylko hub i telefon z PIN-em. Samo sterowanie idzie potem protokołem Apple, opisanym w [apple-home.md](apple-home.md).

## Zegar i wersja opisu

Odpowiedź na handshake telefonu niesie 4 bajty z zegarem sterownika. Stan kończy się zegarem (u32, milisekundy) i numerem wersji opisu (u8). Kto widzi inny numer niż w ostatnim `Info`, pyta o `Info` jeszcze raz.

## Pierwsza konfiguracja

Nowy sterownik, czyli bez huba, PIN-u i telefonów, tworzy otwartą sieć `Watra-<id>`. Sam rozdaje w niej adresy (DHCP) i na każde pytanie o nazwę odpowiada swoim adresem, dzięki czemu telefon sam proponuje otwarcie strony.

- Logowanie działa wtedy z pustym hasłem i tylko w tej sieci. Pakiety są więc szyfrowane, a hasła domowej sieci nie podsłucha nikt, kto tylko słucha.
- Telefon może wtedy wyłącznie obejrzeć stan, wyszukać sieci i wysłać `Setup`: nazwę, sieć, PIN i hasło Bluetooth razem.
- Sterownik łączy się z podaną siecią i zapisuje wszystko naraz dopiero po otrzymaniu adresu. Po nieudanej próbie, najwyżej 30 s, nic się nie zmienia, a telefon dostaje powód. Tak samo działa późniejsza zmiana sieci: wraca poprzednia.
- Po udanej konfiguracji sieć sterownika działa jeszcze 2 minuty, żeby telefon poznał nowy adres. Do tego czasu może już tylko patrzeć, a potem jego klucz przepada i w domu loguje się PIN-em. Strona nie zapisuje tego klucza, bo adres `192.168.4.1` ma każdy nowy sterownik.
- Sparowanie po kablu przerywa trwającą konfigurację: kto ma kabel, jest właścicielem.

Reset fabryczny usuwa konfigurację i losuje nową tożsamość. Dawne pomiary pozostają w pamięci do nadpisania. Od tej chwili do restartu sterownik niczego już nie przyjmuje ani nie zapisuje. Można je przywrócić z panelu, z huba, po kablu albo przytrzymując BOOT przez 10 s.

## Ustawienia a zmiana firmware'u

Po nieudanej aktualizacji wraca starsza wersja i musi zastać swoje ustawienia.

- **Format tylko rośnie na końcu.** Starsza wersja pomija pola, których nie zna, a nowsza przyjmuje dla brakujących wartość domyślną. Pilnuje tego test ze stałymi bajtami.
- **Wersja na próbie nie zmienia ustawień.** Każda zmiana, także parowanie i reset, kończy się odmową. Telefon może się zalogować PIN-em, a sterownik zapamięta go dopiero po potwierdzeniu tej wersji.
- **Nieczytelne ustawienia to nie to samo co brak ustawień.** Nową tożsamość dostaje tylko płytka, na której nic nie zapisano albo został sam przerwany zapis. Wersja na próbie, która nie umie odczytać ustawień, od razu ustępuje starszej. Każda inna niczego nie kasuje, z nikim nie rozmawia i świeci na czerwono. Wtedy trzeba wgrać poprzedni firmware albo skasować wszystko, przytrzymując BOOT przez 10 s.
- Liczy się tylko najnowsza kopia. Gdy jest nieczytelna, starsza nie wraca, bo mogłaby przywrócić cofnięte prawa.

## Wydania firmware'u

Plik wydania to 128 bajtów nagłówka i obraz: `WATRAFW1`, model (16 bajtów), numer wydania i rozmiar (po 4), SHA-256 obrazu i podpis ECDSA P-256 tego wszystkiego. Sterownik wie więc po pierwszych 128 bajtach, czy chce resztę.

- Klucz publiczny jest wkompilowany w firmware (`crates/watra-node/src/release.pub`). Skradziony PIN ani przejęty hub nie wystarczą, żeby wgrać obcy kod.
- Sterownik odrzuca wydanie dla innego modelu i każde, które nie jest nowsze od działającego, bo stare mogą mieć znane błędy.
- `tools/release.sh` najpierw uruchamia obraz na płytce, a potem podpisuje dokładnie te same bajty.
- Kto ma klucz i dostęp do sesji, może wgrać wszystko. Klucz leży poza repozytorium, a hasło do niego w pęku kluczy macOS, który pyta o zgodę. Utrata klucza oznacza, że następną aktualizację każdego sterownika trzeba wgrać kablem.

## Aktualizacja

`Update` (23) przyjmuje hub albo telefon z PIN-em, na każdym łączu. Hasło Bluetooth, link i telefon w trakcie pierwszej konfiguracji nie wystarczą.

| Krok | Treść | Co robi |
|---|---|---|
| brak | | Tylko pyta o stan |
| 1, początek | 128 bajtów nagłówka | Sprawdza podpis, model, numer i rozmiar. Niczego nie kasuje |
| 2, kawałek | `[numer u32][miejsce u32][1024 bajty]` | Zapisuje i odczytuje z powrotem. Ostatni kawałek może być krótszy |
| 3, instalacja | `[numer u32][opcjonalny SHA-256 obrazu]` | Sprawdza sumę całości i uruchamia nową wersję na próbę |
| 4, potwierdzenie | `[numer u32]` | Zostawia wersję, która działa |
| 5, sprawdzenie | | Pobiera podpisany nagłówek z watra.cc |
| 6, sprawdzanie codzienne | `[0 lub 1]` | Zapisuje zgodę w ustawieniach, domyślnie wyłączone |
| 7, pobranie | `[numer u32]` | Pobiera wyłącznie wcześniej sprawdzone wydanie. Do instalacji nadal potrzeba kroku 3 |
| 8, weryfikacja | `[numer u32][SHA-256 obrazu]` | Porównuje sumę całego obrazu z podpisanym nagłówkiem bez zmiany obrazu startowego |

W sieci lokalnej panel przesyła od 2 do 16 pełnych pakietów kroku 2 przez jeden `POST /packets`. Każdy ma 1072 bajty, własny licznik sesji i identyfikator żądania. Sterownik przetwarza je kolejno i zwraca tylko zaszyfrowaną odpowiedź na ostatni pakiet. Jej pole postępu obejmuje wyłącznie ciągły zapis od początku obrazu. Po przerwaniu transmisji panel powtarza krok 1 i wznawia zapis od potwierdzonego miejsca. Krótszy ostatni fragment, tunel i Bluetooth korzystają z pojedynczych pakietów.

Po przesłaniu pliku panel wykonuje krok 8. Dopiero po wybraniu „Zainstaluj” wysyła krok 3 z tą samą sumą, żeby podmiana wydania o tym samym numerze nie zmieniła wyboru użytkownika.

Każda odpowiedź jest taka sama: `[0 albo powód odmowy][sekundy do końca próby u16][działający numer u32][przesyłany numer u32][ile bajtów już jest u32]`. Po zerwanym połączeniu wystarczy więc powtórzyć początek i wysyłać od wskazanego miejsca, także innym łączem albo z innego urządzenia. Postęp jest tylko w pamięci, restart zaczyna przesyłanie od zera.

Sterowniki z [obsługą HTTPS](updates.md) dopisują do raportu `[codziennie u8][stan u8][numer oferty u32][rozmiar obrazu u32]`. Stany od 0 do 8 oznaczają kolejno brak sprawdzenia, sprawdzanie, brak nowszej wersji, ofertę, rozpoczęcie pobierania, zapis, gotowość do instalacji, błąd i brak jakiegokolwiek wydania dla tego modelu. Stan 9 oznacza, że zabrakło pamięci RAM na bufor pobierania. Sterownik zwalnia bufory i pozwala przesłać podpisany plik przez sesję.

- **Aktualizacja wymaga podpisanego obrazu.** Pierwsze 4 bajty sterownik zapisuje dopiero po sprawdzeniu całości. Bez nich bootloader nie uruchomi obrazu, nawet gdy drugi jest uszkodzony.
- **Poprzedni obraz pozostaje na płytce.** Awaria przed uruchomieniem mechanizmu powrotu może wymagać kabla USB. Nowa wersja trafia do miejsca, z którego nic nie działa. Dopóki jest na próbie, sterownik nie przyjmie następnej, bo skasowałaby poprzednią.
- **Próba trwa 10 minut** i kończy się powrotem do starej wersji, jeśli nikt nie potwierdzi nowej albo sterownik zrestartuje się wcześniej. Samo połączenie niczego nie potwierdza: po USB hub połączy się też z wersją, w której nie działa Wi-Fi.
- **Kto wysłał, ten potwierdza.** Hub albo panel robi to sam, ale dopiero wtedy, gdy wróciło wszystko, co działało przed aktualizacją: Wi-Fi i tunel. Inaczej nie robi nic i po 10 minutach wraca stara wersja. Człowiek może też sam wybrać „Zostaw nową wersję” albo „Wróć do poprzedniej”.
- **Hub bierze pliki `*.watra` z `~/.watra-release`** (opcja `--releases`) i proponuje najnowszy dla danego modelu. Podpisu nie sprawdza, bo decyduje sterownik. W panelu plik wybiera się w telefonie, a strona musi zostać otwarta do końca wysyłania. Po jej zamknięciu wybór tego samego pliku wznawia przesyłanie.
- **Przekaźnik ma pierwszeństwo.** Zapis flasha zatrzymuje na chwilę cały sterownik, więc w trakcie impulsu odpowiada on „zajęty” na każdy krok, także na potwierdzenie. Tak samo przed restartem: nikt nie potwierdzi wersji, którą ktoś właśnie odrzucił.

## Encje

Sterownik sam opisuje, co potrafi: lista encji z numerem, rodzajem (czujnik, wejście, światło, pin, przełącznik, przycisk), jednostką i nazwą. Hub i front-end nie znają konkretnych płytek.

## Model zagrożeń

| Zagrożenie | Ochrona |
|---|---|
| Podsłuch Wi-Fi, Bluetooth lub kabla | Szyfrowanie całej treści |
| Podszycie się pod hub lub sterownik | Wzajemne uwierzytelnienie kluczami z parowania |
| Powtórzenie lub opóźnienie pakietu | Okno liczników, znacznik czasu, numery żądań |
| Fałszywy punkt dostępowy | Co najmniej WPA2, a protokół i tak nie ufa sieci |
| Zajęcie połączeń Bluetooth | Są trzy. Każde bez sesji Watra kończy się po 15 s, a po 5 s, gdy zajęte są wszystkie. Obcy dostaje też mniejszą część kolejki |
| Zajęcie połączeń z panelem | Limit czasu na żądanie, a sesje i rozpoczęte logowania mają osobne miejsca dla domu, internetu i Bluetooth |
| Podsłuch lub fałszywe polecenia w panelu bez huba | Ta sama sesja co na innych łączach, logowanie nie wysyła hasła |
| Zgadywanie PIN-u | Jedna próba na logowanie, po pięciu rosnące przerwy, brak oczywistych haseł |
| Podsłuch przez pośrednika tunelu | Ta sama sesja, klucz nie opuszcza telefonu |
| Zalewanie handshake'ami z internetu | Osobny limit prób, więc sieć domowa działa dalej |
| Zgubiony telefon | Zmiana PIN-u wylogowuje go od razu, a link cofa się osobno |
| Ktoś z linkiem próbuje zrobić więcej | Klucz linku ma prawo do jednego przycisku |
| Przytrzymane naciśnięcie | Termin według zegara sterownika |
| Zgadywanie kodu Apple Home | Kod losuje sterownik, działa do pierwszego parowania i najwyżej 100 prób |
| Ktoś z Apple Home próbuje zrobić więcej | Ta droga zna tylko jeden przycisk |
| Złośliwa strona otwarta w tej samej przeglądarce | Hub: tylko `127.0.0.1`, kontrola `Host` i `Origin`, ciasteczko `HttpOnly` i `SameSite=Strict`, ścisłe CSP |

### Czego jeszcze nie chronimy

- **Dostęp fizyczny do płytki.** Kto ma kabel, może odczytać flash z kluczem, hasłem Wi-Fi i tokenem tunelu albo wgrać inny firmware. Rozwiązaniem jest Secure Boot i Flash Encryption, ale palą one eFuse'y nieodwracalnie, więc czekają na decyzję.
- **Pierwsza konfiguracja.** Dopóki sterownik jest nowy, ustawi go każdy w zasięgu, a kto aktywnie podszyje się pod jego otwartą sieć, pozna hasło domowego Wi-Fi. Kto tego nie chce ryzykować, podaje ustawienia przy wgrywaniu, po kablu.
- **Przycisk BOOT.** Kto ma dostęp do płytki, może ją wyczyścić. Nie przejmie przez to starych ustawień, ale sterownik przestanie działać do nowej konfiguracji.
- **Podmiana strony panelu w sieci domowej.** Strona idzie zwykłym HTTP. Kto jest w tej samej sieci i potrafi podszyć się pod sterownik, może podsunąć własną stronę i wykraść wpisany PIN albo klucz z przeglądarki. Samo podsłuchiwanie nie wystarczy. Wykradziony klucz nie zadziała poza domem, ale PIN zadziała wszędzie. Kto nie ufa swojej sieci domowej, podaje PIN tylko pod domeną z HTTPS. Usunie to dopiero HTTPS w domu.
- **Podmiana strony przez Cloudflare.** Przy włączonym tunelu Cloudflare podaje stronę, więc mogłoby ją podmienić i wykraść PIN lub klucz. Kto nie chce mu ufać, nie włącza tunelu.
- **Przekazany link.** Link działa u każdego, kto go dostanie: przesłany dalej, odczytany z historii przeglądarki albo z kopii zapasowej komunikatora. Można go tylko cofnąć. Dlatego każda osoba dostaje osobny.
- **Zajmowanie Bluetooth.** Kto stoi blisko i bez przerwy łączy się od nowa, może utrudnić połączenie innym. Limity tylko skracają taką przerwę.
- **Zagłuszanie radia** i zalewanie pakietami. Zostaje wtedy kabel.
- **Rozładowanie baterii.** Kto zagłusza radio, sprawi, że sterownik będzie po każdym wybudzeniu szukał huba przez 30 s zamiast kilku.
- **WPA3.** Sterownik radiowy go nie obsługuje, sieć musi pozwalać na WPA2.
- **Konto użytkownika na komputerze z hubem.** Kto je przejmie, ma klucze z `~/.watra`. Inny program na tym samym komputerze, który wystawi stronę na `127.0.0.1`, może też dostać ciasteczko sesji, bo ciasteczka nie rozróżniają portów.

## Historia temperatury układu

Sterownik sam zapisuje jeden pomiar na minutę, nawet bez huba, telefonu i sieci.
Panel sterownika pokazuje godzinę, dobę lub 7 dni (10 080 minut pracy).
Zegar RTC odmierza czas także w głębokim śnie. Przeglądarka przelicza wiek próbek
na przybliżone daty według własnego zegara. W głębokim śnie zegar może się rozjechać. Po restarcie innym niż wybudzenie
sterownik kontynuuje zapis za ostatnią zajętą pozycją. Wykres przerywa linię
i ostrzega, że wcześniejsze daty pomijają nieznany czas przerwy.

Partycja `watra_log` zajmuje ostatnie 64 KiB z 4 MiB. Każdy z 16 sektorów
mieści 960 minut. Nagłówek zawiera identyfikator sterownika i numer bloku.
Po resecie fabrycznym nowa tożsamość nie widzi poprzednich pomiarów.
Starsze dane fizycznie znikają przy ponownym użyciu sektora. Słowo pomiaru
zawiera wartość i jej dopełnienie, dzięki czemu niepełny zapis zostawia lukę.

`History` (19) działa w zaszyfrowanej sesji huba lub właściciela z PIN-em.
Argument to u32, górna granica minut bez tej granicy (0 zaczyna od najnowszej).
Odpowiedź zawiera faktyczną granicę u32, kursor kolejnej strony u32 (0 kończy)
i do 480 wartości u16 od najnowszej. 0xffff oznacza brak pomiaru.
Bit 15 oznacza początek po utracie zegara, pozostałe bity to setne części °C
powiększone o 10 000. Panel huba nadal korzysta z własnej historii godzinnej.
