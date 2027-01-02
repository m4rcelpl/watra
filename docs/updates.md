# Firmware releases

Run from a clean, up-to-date main checkout on macOS with Git, GitHub CLI,
the firmware toolchain and the original signing key in Keychain. Push the
reviewed source and optional bilingual notes in `docs/releases/N.md` first.
The repository must allow GitHub Actions. Only the local Mac signs firmware.

- `tools/release.sh --preview all` creates a signed GitHub prerelease for
  manual testing without hardware. The hub and stable site skip these builds.
- `tools/release.sh all` boots the exact image on every selected board before
  signing a new stable number. Stop the hub first. For model-specific changes
  replace `all` with IDs from `firmware/boards.txt`. Resume an incomplete test
  at the same commit with the same selection. Use WATRA_PORT to choose a port.
- The release tag triggers native Watra Flash builds for macOS, Linux and
  Windows. The publisher verifies each signed package against the archived
  ELF, waits for all three builds and publishes the files and SHA256SUMS.
  Find local copies in `dist/release-N/`. The macOS signature is local only.
- After an interrupted upload, retry `tools/publish.sh N` at the tag. If a
  build failed, rerun it in Actions first. Never reuse a published number.
- Stable publishing needs an authenticated Wrangler CLI and WATRA_PAGES_PROJECT
  for a Pages project whose production branch is main. This deploys the entire
  site.
- Cloudflare Pages also deploys by itself when a push to main changes the site.
  Connect the repository to Pages (not Workers) with the build command
  `node tools/build-site.mjs`, the output directory `dist/site` and the watch
  paths `landing/*` and `tools/build-site.mjs`. The build restores the firmware
  of all stable releases from GitHub. It does not start when a release is
  published: without Wrangler, retry the last deployment in the Pages dashboard
  afterwards, then check that `firmware/<id>/latest` is there. Never publish `landing` alone: a
  deployment replaces the whole site, and controllers would lose updates.
- Retry only the deployment with `tools/deploy-firmware.sh N`. It restores all
  stable packages from GitHub and verifies the served files on watra.cc.
  Each model gets `firmware/<id>/<N>.watra` and a 128-byte signed header at
  `firmware/<id>/latest`. Serve both over HTTP/1.1 with Content-Length, no
  redirects, compression or chunked transfer.

## On the device

The owner can check manually or enable daily checks in the controller panel.
After boot or opt-in the first check waits one to five minutes, then repeats
after 24 hours plus random jitter. Timers run only while awake. Devices in
deep sleep may need a manual check. The host sees the source IP, board ID and
requested file. There is no device identifier in the request.

The TLS client checks the hostname and the certificate chain up to one of
three roots: GTS Root R4 (Google Trust Services), Root YE (Let's Encrypt) and
SSL.com TLS ECC Root CA 2022. Cloudflare picks the issuer and may change it at
any renewal, so never pin an intermediate. These are all the authorities
Cloudflare uses for such certificates now. A new one would need a local
update. Like the tunnel client it has no wall clock, so it checks neither
dates nor revocation. The independent P-256 release signature binds model,
number, length and image hash. Both local and online updates use the same
release key.

Keep the panel open after approving installation. The controller downloads
the image over Wi-Fi while the authenticated panel monitors progress and
requests installation. After restart the panel checks the previously working
connections before confirming. Without confirmation the device returns to the
previous image after ten minutes. Local updates from a file or hub remain
available without internet access.
