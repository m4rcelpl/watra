# Apple Home

[Polski](apple-home.md) · [User guide](guide.md)

A controller can expose one button to the Home app on your home Wi-Fi. [Watra’s HAP implementation](../crates/watra-hap/) communicates directly with the iPhone. No Watra hub or tunnel is required. Watra is uncertified and outside the MFi Program. This integration is intended for personal use. See [third-party notices](../THIRD_PARTY.md).

## Pair a button

1. In the controller or hub panel, choose **Share or edit → Apple Home → Add to Apple Home**. To test without a relay, create a button for the onboard LED.
2. On an iPhone on the same Wi-Fi, choose **Home → + → Add Accessory**. Scan the QR code, or choose **More options**, select the button and enter the code.
3. Expect an uncertified accessory warning. Choose **Add Anyway** if you accept it.

Manage household members in the Home app. Removing the accessory there also disables the integration on the controller. Replacing the button, deleting it or disabling the integration cuts off existing pairings. Remove the old accessory from Home before adding its replacement because the accessory identifier stays the same.

## Behaviour and access

A switch retains its state. A pulse switches itself off and cannot be shortened by switching it off early. Home tiles reflect changes from the panel and links. If a full-screen view looks stale, return to the tiles. Remote control requires an Apple home hub such as a HomePod or Apple TV.

- HAP is off by default. When enabled it advertises the button name on the home network and uses port 8481. It is unavailable on the setup network, USB and Bluetooth.
- The paired Watra hub or a phone with PIN access can enable it. The controller generates a setup code and erases it on first pairing. One connection is always kept for a phone that has not been verified, and paired ones share the rest. After 100 failed attempts pairing closes until restart. The first paired controller can admit other household devices, up to 16 pairings in total.
- Apple uses separate authenticated sessions with SRP-6a, Ed25519, X25519 and ChaCha20-Poly1305. Only the chosen button is exposed. Household members can operate it without a Watra PIN. Changing the PIN leaves Apple access intact. Consider who can speak to a nearby HomePod.
- A timed write (`tw`) needs a `/prepare` request valid for at most six seconds. Missing or expired preparations are rejected. HAP reports failures explicitly.
- Home will report an unresponsive accessory during deep sleep. The simulator supports configuration but cannot pair with Apple devices.
