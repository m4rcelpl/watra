//! What the program says about its work, in Polish and in English.

/// The name of a part of the work.
pub fn step_name(code: &str, en: bool) -> &'static str {
    let (pl, eng) = match code {
        "check" => ("Sprawdzam plik", "Checking the file"),
        "write" => ("Wgrywam system", "Writing the firmware"),
        "verify" => ("Sprawdzam zapis", "Verifying what was written"),
        "boot" => ("Łączę się z płytką", "Talking to the board"),
        "connect" => ("Łączę się z płytką", "Connecting to the board"),
        "update" => ("Wysyłam nową wersję", "Sending the new version"),
        "trial" => ("Sprawdzam, czy nowa wersja działa", "Checking that the new version works"),
        "setup" => ("Zapisuję ustawienia", "Applying the settings"),
        _ => ("Pracuję", "Working"),
    };
    if en { eng } else { pl }
}

/// What went wrong, and what the person can do about it.
pub fn message(code: &str, en: bool) -> &'static str {
    let (pl, eng) = match code {
        "no_address" => ("Wpisz adres płytki.", "Enter the address of the board."),
        "unplugged" => (
            "Płytka została odłączona. Podłącz ją i wybierz jeszcze raz.",
            "The board was disconnected. Connect it and choose it again.",
        ),
        "address" => (
            "Płytka nie odpowiada. Sprawdź adres, zatrzymaj Hub i upewnij się, że płytka jest sparowana z tym komputerem.",
            "The board does not answer. Check the address, stop the hub and make sure the board is paired with this computer.",
        ),
        "unpaired" => (
            "Ten komputer nie zna jeszcze żadnej płytki. Pierwszy raz zrób to przez kabel USB.",
            "This computer does not know any board yet. Use a USB cable the first time.",
        ),
        "lost" => (
            "Połączenie zostało przerwane. Jeśli nowa wersja nie działa, płytka sama wróci do poprzedniej po 10 minutach.",
            "The connection was lost. If the new version does not work, the board goes back to the previous one after 10 minutes.",
        ),
        "file" => (
            "To nie jest plik, którego potrzebuję, albo jest uszkodzony. Pobierz go jeszcze raz.",
            "This is not the file I need, or it is damaged. Download it again.",
        ),
        "signature" => (
            "Ten plik nie jest oryginalnym wydaniem Watry. Pobierz go jeszcze raz.",
            "This file is not an original Watra release. Download it again.",
        ),
        "model" | "other_model" => {
            ("Ten plik jest dla innego modelu płytki.", "This file is for another model of the board.")
        }
        "chip" => (
            "Nie mogę się połączyć z układem płytki. Podłącz ją jeszcze raz, najlepiej bezpośrednio do komputera. Watra działa na ESP32-C6 z pamięcią co najmniej 4 MB.",
            "Cannot reach the chip on the board. Connect it again, preferably straight to the computer. Watra needs an ESP32-C6 with at least 4 MB of flash.",
        ),
        "failed_write" => (
            "Zapis się nie udał, więc płytka może teraz nie działać. Sprawdź kabel i zainstaluj system jeszcze raz.",
            "Writing failed, so the board may not work now. Check the cable and install the firmware again.",
        ),
        "port" => (
            "Płytka nie odpowiada. Zatrzymaj Hub, zamknij inne programy używające USB i podłącz płytkę jeszcze raz.",
            "The board does not answer. Stop the hub, close other programs that use USB and connect the board again.",
        ),
        "scan" => ("Nie mogę sprawdzić portów USB.", "Cannot check the USB ports."),
        "failed_setup" => (
            "System jest na płytce, ale nie wszystkie ustawienia udało się zapisać. Możesz je zmienić w panelu.",
            "The firmware is on the board, but some settings could not be saved. You can change them in the panel.",
        ),
        "pair" => (
            "Płytka nie rozpoznaje tego komputera. Jest sparowana z innym Hubem i tylko z nim współpracuje.",
            "The board does not recognise this computer. It is paired with another hub and works only with that one.",
        ),
        "store" => {
            ("Nie mogę otworzyć danych Huba w folderze .watra.", "Cannot open the hub data in the .watra folder.")
        }
        "weak" => (
            "PIN i hasło Bluetooth muszą mieć co najmniej 6 znaków i nie mogą być proste, jak 123456.",
            "The PIN and the Bluetooth password need at least 6 characters and cannot be simple, like 123456.",
        ),
        "settings" => (
            "Sprawdź Wi-Fi: hasło ma od 8 do 63 znaków i wymaga nazwy sieci. Nazwy nie mogą być zbyt długie.",
            "Check the Wi-Fi: a password has 8 to 63 characters and needs a network name. Names cannot be too long.",
        ),
        "wifi" => (
            "System jest na płytce, ale nie połączyła się z Wi-Fi. Sprawdź nazwę sieci i hasło.",
            "The firmware is on the board, but it could not join the Wi-Fi. Check the network name and password.",
        ),
        "old_release" => (
            "Płytka ma już tę wersję albo nowszą. Wybierz nowsze wydanie.",
            "The board already has this version or a newer one. Choose a newer release.",
        ),
        "went_back" => (
            "Nowa wersja nie zadziałała, więc płytka wróciła do poprzedniej.",
            "The new version did not work, so the board went back to the previous one.",
        ),
        _ => (
            "Coś poszło nie tak. Sprawdź połączenie i spróbuj ponownie.",
            "Something went wrong. Check the connection and try again.",
        ),
    };
    if en { eng } else { pl }
}
