# Watra protocol

[Polski](protocol.md) · [User guide](guide.md) · [Threat model](#threat-model)

[Shared protocol code](../crates/watra-proto/) defines the wire format. [Controller code](../crates/watra-node/) handles identity, sessions, permissions and persistence. Hardware and the simulator use the same request handlers.

## Transports and pairing

| Transport | Framing | Noise prologue |
| --- | --- | --- |
| USB | Zero-terminated COBS | `watra1/u` |
| Wi-Fi | UDP port 40404 | `watra1/w` |
| Bluetooth LE | GATT chunks with sequence byte | `watra1/b` |

A packet fits in 1,200 bytes. All three transports carry `HELLO`, `ANSWER` and `DATA`. Only USB supports hub pairing. A new controller generates an X25519 key. The hub reads its public key over USB and supplies its own. The controller remembers one hub and only responds to that hub over UDP. Bluetooth starts when a hub is paired or a Bluetooth password is configured.

## Hub sessions and retries

`Noise_KK_25519_ChaChaPoly_SHA256` authenticates both peers using previously exchanged keys and establishes fresh session keys. Prologues separate transports. The first message includes an increasing timestamp. A new session replaces the old one only after valid data arrives. ChaCha20-Poly1305 protects data with counters and a 64-packet receive window.

- The hub maintains separate sessions, pings every two seconds and renews sessions every 30 minutes. It prefers USB, Wi-Fi, then Bluetooth. After 400 ms without an answer it retries the same request on another available link.
- The controller executes a request number once, returns its cached answer for a duplicate and rejects older requests. State is sent over all live links. The hub uses the first copy.
- Request numbers use the same monotonic millisecond clock as the hub handshake. Requests older than six seconds return `stale`. Delaying the handshake itself is bounded by the hub’s handshake timeout. The hub drops a command that waited more than three seconds for a free link. A forged answer does not end a pending handshake.
- A failed radio can be skipped after a restart. Further attempts back off from one minute to about 17 hours. Each restart turns outputs off. A trial firmware must restore previously working radios. Power loss resets the retry delay. The hub can run without networking and retries opening it every ten seconds.

## Power saving

The persistent `power_save` entity has the same ID on all boards. The controller wakes every minute to sample temperature without radio and every five minutes to contact the hub over all links. It stays awake for three seconds after reporting, 15 seconds after a user command, or 30 seconds looking for an absent hub. An active panel can extend that window.

Repeated `SLEEP` messages announce the planned sleep duration. The controller then stops accepting commands. The hub rejects commands while asleep except for a pending power-saving change, delivered on wake. Outputs and buttons are unavailable in sleep.

## Browser access

The controller serves the panel over HTTP on port 80 by IP or `watra-<id>.local`. WebAssembly built from [watra-proto](../crates/watra-proto/) runs in the browser. The browser exchanges packets over `POST /packet` or Bluetooth. [Cloudflare Tunnel](tunnel.en.md) forwards the same protocol. The controller accepts a tunnel token through an authorised encrypted session and never returns it.

### Sign-in and permissions

SPAKE2 (RFC 9382, P-256) proves knowledge of a password without sending it during login. Setting a new password uses the encrypted session so the controller can check its strength and save a verifier.

| Packet | Purpose |
| --- | --- |
| `ASK`, `ABOUT` | Read controller ID and setup status |
| `LOGIN`, `LOGIN_ANSWER` | Exchange SPAKE2 points |
| `LOGIN_PROOF` | Protected phone proof and new public key |
| `LOGIN_DONE` | Controller proof and public key |
| `LOGIN_REFUSED` | Retry delay in seconds |
| `PHONE_HELLO` | Noise handshake with phone key ID and `watra3/h` prologue |

The controller remembers up to seven PIN phones and seven Bluetooth-password phones, evicting the oldest in each group. Changing the PIN revokes other PIN phones. Changing the Bluetooth password revokes its whole group. Password changes, pairing and setup completion invalidate pending logins. A revoked phone cannot finish a pending network change.

Home, internet and Bluetooth have separate failure counters. After five failures the wait starts at 30 seconds and doubles up to one hour. The counters survive sleep and restarts. Only a successful login or a loss of power clears them. A password has at least six characters, four of them different, and is neither a row nor a common pattern. Bluetooth phone access requires a Bluetooth password. That password permits observation and control over Bluetooth only. PIN access permits configuration, except removing Wi-Fi or the PIN and enabling sleep.

**A key made without HTTPS works only at home.** Somebody on the home network could steal the key of a phone that signed in there, or of a link made for it. The controller marks such keys and refuses them from the internet and over Bluetooth. Keys from before this change have no mark and work as before.

### Sessions and caching

Phone requests must increase within a session. Sessions are bound to their origin, expire after ten idle seconds and require a still-authorised key on every packet. Both `POST /packet` and local `POST /packets` refuse a foreign `Origin` or `Host`. An HTTP refusal returns 403 without details. The handshake returns a four-byte controller clock. State ends with a millisecond clock (u32) and description revision (u8). A changed revision prompts another `Info`.

Compressed assets carry a shared version in their URLs. HTTPS pages can cache the whole panel and refresh it in the background. The service worker keeps the controller and shared button pages with the assets each version references. The device TCP server supports eight connections, waits up to five seconds for a whole request, sends assets from flash and uses SACK feedback.

## Initial setup and recovery

A controller without a hub, PIN or remembered phones creates an open `Watra-<id>` network. DHCP and DNS direct clients to `192.168.4.1`. Setup uses an empty password only on the initial network, still within an encrypted session. It protects against passive observation but cannot authenticate the access point to the owner.

A setup client can inspect state, scan and submit `Setup` with name, network, PIN and Bluetooth password. The controller commits them together after obtaining an IP address. A failed trial lasts at most 30 seconds and leaves the previous configuration intact. After success the guest can read the address for two minutes. Its key is discarded. Pairing over USB interrupts setup.

A factory reset replaces the identity and clears configuration. The controller stops processing requests until restart. Use the panel, hub, USB or hold BOOT for ten seconds. Old temperature data becomes inaccessible but may remain in flash until overwritten.

## Buttons and links

Up to six controls map pins to switches or timed pulses. A control owns its pin and cannot be moved to another pin through an edit. Restart, sleep or editing turns the output off. A second press cannot prolong a pulse (100 ms to 10 seconds). Switches accept 0 or 1 and pulse buttons accept 2.

| Request | Payload and effect |
| --- | --- |
| `Control` (20) | ID, pin, inversion, pulse in ms (u16), name. Zero ID creates. ID alone deletes the control and links. |
| `Share` (21) | Public key, control ID, recipient name, and a final `1` if the link works only at home. A four-byte key ID alone revokes. |
| `Controls` (22) | Read buttons and links without private keys. |
| `Apple` (24) | Empty reads status, zero disables, a control ID starts new pairing. Returns control, pairing count, setup code and QR payload. Codes disappear after pairing. |

A button `Set` includes a deadline up to six seconds ahead on the controller clock. The clock starts at a random value on boot. Missing or expired deadlines return `stale`. The client cancels a pending press on page hide and distinguishes a command never sent from one without confirmation. It does not automatically repeat an uncertain press.

A `/przycisk#…` link carries a fresh private key, controller public key, button ID, type and name in the URL fragment. The fragment is absent from HTTP requests. The controller stores only the link’s public key and metadata. It supports twelve links, each limited to description, state and operation of one button. The description leaves out the name, model, version and address of the controller. Successful revocation takes effect immediately, including for open pages. A failed save leaves the link active.

Create remote links from the intended domain. Changing the PIN does not revoke links or [Apple Home](apple-home.en.md) pairings. Only the hub or a PIN phone can enable Apple access. Replacing the button removes earlier Apple pairings.

## Firmware updates

The hub or PIN phone sends `Update` (23). Setup guests, shared links and Bluetooth-password access cannot update firmware. The hub offers the newest matching `.watra` from `~/.watra-release` or `--releases`. The panel accepts a local file. No update server is involved.

A 128-byte header contains `WATRAFW1`, model (16 bytes), release and image size (u32 each), SHA-256 digest and ECDSA P-256 signature. The controller checks the embedded [public key](../crates/watra-node/src/release.pub), model, increasing version and size. [Release tooling](../tools/release.sh) boots each board image before signing a stable release. Previews can be signed without hardware tests. Protect the signing key and its macOS Keychain password. Losing them requires USB installation to change the trusted key.

| Step | Payload | Result |
| --- | --- | --- |
| Empty | None | Read progress |
| 1 | Header | Validate before erasing |
| 2 | Release and offset (u32 each), up to 1,024 bytes | Write and read back a chunk |
| 3 | Release (u32), optional SHA-256 digest | Check the selected image, verify its digest and start trial |
| 4 | Release (u32) | Confirm trial |
| 5 | None | Check for a signed release on watra.cc |
| 6 | Daily checks enabled (u8) | Save the preference |
| 7 | Release (u32) | Download the checked offer |
| 8 | Release (u32), SHA-256 digest | Verify the complete image without making it bootable |

For file uploads, the local panel streams 2 to 16 full step 2 packets per `POST /packets`. Each 1,072-byte packet has its own authenticated counter and request ID. The controller processes one packet per connection per poll. Only the final encrypted reply is returned, reporting the contiguous bytes saved. A short final chunk, Bluetooth and tunnel transfers use individual packets.

After step 8 the panel waits for the user to select “Install”. It includes the same digest in step 3 so another image with the same release number cannot replace the approved one.

Replies contain a refusal code or zero, remaining trial seconds (u16), running version, incoming version and bytes received (u32 each). Repeat step 1 to resume at the reported offset, even over another link. Transfer progress is lost on restart.

- The first four image bytes are committed only after verification. The inactive slot receives the update. A trial blocks another update. Flash operations wait for relay pulses to finish.
- The sender normally confirms after previously working Wi-Fi and tunnel connections return. Manual confirmation or rollback is also available. Restart before confirmation or ten minutes without confirmation normally restores the previous version. A failure before the rollback code runs may require USB.
- Settings are append-only in format. Older versions ignore extra fields and newer versions supply defaults for missing ones. Trials block changes, pairing and reset. Phone access during a trial becomes persistent only after confirmation.
- Only the latest configuration copy counts, so revoked access cannot return from an older copy. An unreadable configuration causes trial rollback or, on a normal boot, a red indicator and no operation. Restore compatible firmware or reset with BOOT. Blank storage or an interrupted first write can create a new identity.

## Temperature history

One chip temperature sample per powered minute is recorded independently of the hub. The panel offers one hour, one day or seven days (10,080 minutes). RTC time can drift during sleep. Browser dates before a restart omit unknown time without power. The chart breaks at discontinuities. The hub maintains a separate one-hour memory buffer.

The final 64 KiB of 4 MiB is `watra_log`. Each of 16 sectors holds 960 minutes and a header with owner and block IDs. A sample and its complement flag interrupted writes. The controller continues after the last occupied position on restart.

`History` (19) requires a hub or PIN session. Supply an exclusive upper minute bound (u32, zero for latest). The reply contains the actual bound, next cursor (both u32, zero cursor ends paging) and up to 480 u16 values newest first. 0xffff marks missing data. Bit 15 marks a clock discontinuity and the remaining bits encode hundredths of °C plus 10,000.

## Threat model

| Risk | Mitigation |
| --- | --- |
| Passive interception or impersonation | Encrypted authenticated sessions following pairing or sign-in |
| Replay or delayed operation | Counters, request IDs, age checks and press deadlines |
| Password guessing | Separate rate limits and password checks |
| Lost phone or unsolicited link use | Revoke phone access by changing the PIN and revoke individual links separately |
| Untrusted websites reaching the hub | Loopback binding, Host and Origin checks, HttpOnly and SameSite=Strict cookie, CSP |
| Apple access beyond the shared control | One exposed button, random pairing code and limited attempts |

### Known limits

- Physical access allows flash reads, replacement firmware and BOOT reset. Secure Boot and Flash Encryption are disabled. Keep keys, Wi-Fi credentials and tunnel tokens private.
- A nearby party can claim an unconfigured device or imitate its setup network. Prefer USB. Use a home network that supports WPA2.
- An active local impersonator could replace the HTTP panel. Cloudflare could replace a tunnel page. Session encryption cannot protect against a malicious page collecting PINs or keys. A key stolen at home does not work elsewhere, but a PIN does. If you do not trust your home network, enter the PIN only on your HTTPS domain.
- Anyone with a copied link, including from browser history or backups, can use it until revoked. Apple household access is independent.
- Somebody nearby who keeps reconnecting can make Bluetooth hard to reach. Limits only shorten this.
- Radio interference and overload can prevent access or increase battery drain. Keep USB and independent physical access available.
- Compromising the hub account exposes `~/.watra`. Cookies are not isolated by port, so other local services on the same host also matter.
