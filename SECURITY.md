# Security

Watra opens gates and doors, so please report a weakness privately and not in a public issue.

## Reporting

Use [GitHub private vulnerability reporting](https://github.com/m4rcelpl/watra/security/advisories/new) when available. If the form is unavailable, open an issue asking only for a private contact channel. Keep all technical details private.

Please include:

- what an attacker can do, and what they need for it: the same network, a link, the board in their hand
- how to repeat it, best with the simulator (`cargo run -p watra-sim -- /tmp/sim.sock`)
- the commit, or the number of the release that the panel shows

Do not send your own PIN, keys, tunnel token, or anything from `~/.watra`. Test only devices that belong to you.

One person maintains this project in their free time. There is no guaranteed time for an answer and no reward, but every report is read.

## Which versions get fixes

Only the newest one. Devices do not look for updates by themselves, because there is no update server: you install a new release from the hub or from the panel.

## What is already known

The threat model is in [the protocol guide](docs/protocol.en.md#threat-model), together with [known limits](docs/protocol.en.md#known-limits). The most important limits:

- Whoever holds the board can read its keys and the Wi-Fi password. Secure Boot and Flash Encryption are not in use.
- A new device takes its settings from anybody in range until somebody has set it up.
- At home the panel comes over plain HTTP. Listening does not reveal the PIN, but somebody who can pretend to be the device could serve a false page.
- With the tunnel turned on, Cloudflare serves the page and could replace it. The tunnel is off by default.
- Nobody outside of the project has audited the protocol or the code.

A new way to use one of these limits is still worth a report.
