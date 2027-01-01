# Remote access through Cloudflare Tunnel

[Polski](tunnel.md) · [User guide](guide.md)

The controller opens an outbound connection to Cloudflare and serves the same panel as at home. This optional, unofficial integration is off by default. It requires no port forwarding, public IP or additional computer. Cloudflare’s terms apply and changes to its service can break the integration. Keep an independent way to open a gate.

## Connect your domain

1. Set a long PIN on the controller. In Cloudflare, select **Networking → Tunnels → Create a tunnel**. Copy the full installation command containing the token. Do not execute it.
2. Under **Routes → Add route → Published application**, choose a hostname on your domain such as `gate.example.com`. Use `http://localhost` for the required service URL. Watra handles the requests itself.
3. Open **Internet access** in Settings. Enter the same domain and paste the token or command. Choose **Save and connect**. A green indicator means the controller has connected.
4. Open your HTTPS address and sign in with the controller PIN. Create any remote button links from that address.

## Trust and limits

The panel sends encrypted Watra session packets to `POST /packet`. Cloudflare sees page assets, addresses and timing. **Cloudflare serves the page** and could replace it with code that collects credentials. Enable remote access only if you accept that trust.

The hub or authorised phone sends the token in an encrypted session. The hub does not retain it. Physical access to flash can expose it. Revoke a lost token in Cloudflare because it can be used to impersonate the panel.

The controller verifies the pinned issuer, server name and handshake signature before sending tunnel credentials. It lacks a wall clock and does not check certificate dates or revocation. A CA change may require new firmware. Remote sign-in has its own rate limit and increasing delays after five incorrect PINs. Consider Cloudflare Access as an additional restriction. The hub shows the domain without a QR code: a mistyped one may belong to somebody who waits for the PIN.

## Implementation

These observations come from cloudflared and interoperability tests on 2026-12-27. They describe the tested service, not a public API contract.

1. [watra-net](../crates/watra-net/) resolves `region1.v2.argotunnel.com` with region 2 as fallback and opens TCP port 7844.
2. [watra-tunnel](../crates/watra-tunnel/) uses TLS 1.3, P-256, AES-128-GCM and the server name `h2.cftunnel.com`. There is no session resumption. Tests also accepted X25519MLKEM768 but rejected plain X25519, ChaCha20-Poly1305, TLS 1.2 and RSA server signatures. The tested CloudFlare Origin SSL ECC Certificate Authority expires on 2029-08-15.
3. The controller acts as HTTP/2 server on its outbound connection. Cloudflare opens a control stream with `cf-cloudflared-proxy-connection-upgrade: control-stream`. Cap’n Proto RPC registers the account, secret and tunnel ID via `registerConnection`. The token encodes JSON fields `a`, `s` and `t` in base64.
4. Each incoming request gets a stream. Response headers use `cf-cloudflared-response-headers`. The controller acknowledges configuration versions but ignores routing rules, serving only [panel assets and packets](../crates/watra-panel/).
5. One connection retries with a delay of 2–60 seconds using a stable identifier. Incoming requests have bounded storage for eight incomplete streams, 128-byte header values and 1,536-byte bodies. A request with more than 64 KB of headers is refused without ending the tunnel, and answers that nobody takes give way to new requests. The simulator can connect to the real service.

## Earlier measurements

With Bluetooth sharing the radio, the board took 7–11 seconds to bring up the tunnel, 5–10 seconds for a first panel load and about 1.6 seconds for later loads. Commands typically took 130–270 ms, occasionally over half a second. The lowest observed free memory was 106 KB. These measurements predate the bilingual panel.

Versioned assets, parallel fetching and deferred settings and history reduce round trips. On the simulator behind a real tunnel, median load times across three runs changed from 994 to 685 ms on first load and 969 to 403 ms on repeat visits. The shared button took 309 ms to reopen and 339 ms including a confirmed press.

For temporary testing, the original experiments used a random `trycloudflare.com` hostname from `POST https://api.trycloudflare.com/tunnel`. These tunnels have no availability guarantee. Treat temporary credentials like permanent ones.
