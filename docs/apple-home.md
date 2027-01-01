# Apple Home

[English](apple-home.en.md) · [Instrukcja](guide.pl.md)

Sterownik sam pokazuje jeden wybrany przycisk w aplikacji Dom. Zna do tego protokół Apple, HomeKit Accessory Protocol (HAP) przez Wi-Fi, w `crates/watra-hap`. Napisaliśmy go sami, bez chmury i bez certyfikatu. iPhone paruje się ze sterownikiem i steruje nim bezpośrednio w sieci domowej. Hub nie bierze w tym udziału.

Watra nie ma certyfikatu Apple i nie należy do programu MFi. Ta funkcja jest przeznaczona do własnych urządzeń w domu, a nie do sprzedaży akcesoriów. Zobacz [THIRD_PARTY.md](../THIRD_PARTY.md).

## Jak włączyć

1. W panelu sterownika albo huba: **Udostępnij lub zmień → Apple Home → Dodaj do Apple Home** przy wybranym przycisku.
2. Na iPhonie w tej samej sieci Wi-Fi: **Dom → + → Dodaj akcesorium** i zeskanuj kod QR. Można też wybrać **Więcej opcji**, nazwę przycisku i wpisać kod.
3. iPhone ostrzeże, że akcesorium nie ma certyfikatu. Wybierz **Dodaj mimo to**.

Bez przekaźnika można to wypróbować na diodzie: przy dodawaniu przycisku wybierz **Dioda na płytce**.

Domowników dodaje się i usuwa już tylko w aplikacji Dom. Usunięcie akcesorium w tej aplikacji wyłącza Apple Home także w sterowniku.

## Co widać w aplikacji Dom

- Przełącznik zostaje przełącznikiem. Przycisk z impulsem włącza się i sam wraca do wyłączonego, a wyłączenie w trakcie niczego nie skraca, tak jak w panelu.
- Zmiana z panelu albo z linku pojawia się na iPhonie sama. Widać ją na kafelku. Przycisk otwarty na cały ekran odświeża się dopiero po powrocie do kafelków, tak działa aplikacja Dom.
- Zamiana na inny przycisk, usunięcie przycisku i wyłączenie odcinają wszystkie telefony od razu. Sterownik ma jednak nadal ten sam numer akcesorium, więc stare trzeba najpierw usunąć w aplikacji Dom. Poprzednią nazwę sterownik od razu odwołuje w sieci, żeby telefon nie proponował jej przy dodawaniu.
- Poza domem działa to tylko przez hub domowy Apple (HomePod albo Apple TV).

## Bezpieczeństwo

- To osobna droga obok sesji Watra, bo o protokole decyduje Apple. Też jest szyfrowana i obie strony udowadniają, kim są (SRP-6a, Ed25519, X25519, ChaCha20-Poly1305). Domyślnie jest wyłączona, a wtedy sterownik niczego nie ogłasza i nie słucha na tym porcie (8481).
- Kto wejdzie tą drogą, może tyle samo co ktoś z linkiem: widzi i używa jednego przycisku. Pozostałych funkcji sterownika tam nie ma.
- Włącza ją tylko hub albo telefon z PIN-em. Kod losuje sterownik i kasuje go, gdy sparuje się pierwszy telefon. Potem to ten telefon dopuszcza domowników i huby domowe, najwyżej 16 razem.
- Jedno miejsce jest zawsze dla telefonu, którego sterownik jeszcze nie sprawdził, a sparowane dzielą się resztą, więc jeden telefon nie zajmie wszystkich. Obcy może wysłać przed sprawdzeniem najwyżej 2 KB, a rozpoczęcie parowania od nowa nie wydłuża jego czasu.
- Po 100 błędnych kodach parowanie zamyka się do restartu. Tyle dopuszcza Apple.
- Kto jest w domu w Apple Home, używa przycisku bez PIN-u Watry, a zmiana PIN-u go nie usuwa. Przełącznik może też włączyć głosem ktoś stojący przy HomePodzie.
- Usługę widać tylko w sieci domowej, nie w sieci konfiguracyjnej sterownika i nie zza routera. Nazwę przycisku widzi tam każdy.
- Inaczej niż w pozostałych częściach systemu, odmowa jest jawna. Wymaga tego protokół.

### Spóźnione naciśnięcie

Sterownik mówi iPhone'owi, że każdą zmianę trzeba zapowiedzieć (`tw`, żądanie `/prepare`). Zapowiedź jest ważna najwyżej 6 s, tak jak naciśnięcie w panelu. Zapis po terminie albo bez zapowiedzi sterownik odrzuca, więc naciśnięcie zatrzymane w złej sieci nie otworzy bramy później.

## Ograniczenia

- Jeden przycisk na sterownik.
- Tylko Wi-Fi. To jedyna funkcja, która nie działa przez USB i Bluetooth, bo wymaga tego Apple. Panel, linki i hub działają niezależnie od niej.
- W trybie oszczędzania energii sterownik śpi, więc aplikacja Dom pokaże brak odpowiedzi.
- Symulator zna ustawienia, ale nie przyjmuje telefonów Apple.
