<p align="center">
  <img src="docs/art/banner.png" width="800" alt="aerie, a lightweight native Bluesky desktop client in Rust: the Discover feed with a post and its image, in a dark window over a blurred Bluesky sky">
</p>

# aerie

A lightweight native Bluesky desktop client written in Rust: an Electron-free, WebView-free app for Windows, macOS and Linux that reads and writes the AT Protocol directly. One small executable, no bundled browser, a few threads and a few megabytes of heap instead of a whole Chromium.

![aerie home feed, light theme](docs/screens/feed-light.png)

<p>
  <img src="docs/screens/thread.png" alt="aerie thread view" width="49%">
  <img src="docs/screens/profile.png" alt="aerie profile page" width="49%">
</p>

> The screenshots show public posts of the official `@bsky.app` account, fetched live through the public read-only API.

## Features

- **Sign in** with your handle or e-mail and an [app password](https://bsky.app/settings/app-passwords). The handle is resolved to its DID and PDS (`did:plc` and `did:web`), tokens refresh themselves, several accounts can be added and switched, and you can also browse without an account.
- **Feeds**: Following, Discover and your pinned and saved custom feeds, endless scrolling, a "new posts" strip that does not move what you are reading.
- **Posts**: clickable mentions, links and hashtags, up to four images, link cards, quote posts, video thumbnails, "replying to" context, content-warning folds for sensitive media.
- **Interactions**: like, repost, reply and quote with instant (optimistic) feedback that rolls back with a clear message if the server refuses.
- **Threads**: ancestors, the focused post and nested replies.
- **Composer**: 300-grapheme counter, automatic mention and link detection, up to four images with alt text (resized and re-encoded locally, EXIF stripped), reply and quote modes, `Ctrl+Enter` to post, drag and drop files.
- **Notifications** with an unread count, **profiles** (posts, replies, media, follow and unfollow), **search** for people and posts.
- **Full-screen image viewer** with arrow keys and alt text.
- **Light and dark theme**, following the system by default.
- Responsive layout: sidebar on wide windows, top bar on narrow ones.

## Install

Download the archive for your system from the [releases page](https://github.com/azorkai/aerie/releases), unpack it and run `aerie` (`aerie.exe` on Windows). There is no installer and nothing is written outside your user config folder.

On Linux you need a working OpenGL driver and a Secret Service provider (GNOME Keyring, KWallet) for the credential store. A desktop entry is included in `packaging/aerie.desktop`.

## Build from source

You need a recent stable Rust toolchain (1.95 or newer).

```sh
git clone https://github.com/azorkai/aerie
cd aerie
cargo build --release
./target/release/aerie
```

Linux build dependencies (Debian and Ubuntu names): `libxkbcommon-dev libwayland-dev libx11-dev libxcb1-dev libgl1-mesa-dev libssl-dev libdbus-1-dev pkg-config`. File dialogs use `zenity` or `kdialog` when one is installed; dropping files onto the composer always works.

Run the checks:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The UI tests render the app headlessly with `egui_kittest`. To regenerate the README screenshots from live public data (read-only, no account needed):

```sh
cargo test --test screens -- --ignored --nocapture live_screens
```

## How it compares with the web app

Same feed, same window size, measured the same way. Values that have not been measured on a given machine are marked as such rather than guessed.

| | aerie | Official web app in a browser |
|---|---|---|
| Runtime | native Rust, OpenGL | browser engine (multi-process) |
| Release executable (Windows x64) | see the release page | not applicable |
| Memory after loading Following and scrolling | to be measured | to be measured |
| CPU while idle | to be measured | to be measured |

`scripts/measure.ps1` produces the numbers: start the app (or a browser showing the same feed), then run `./scripts/measure.ps1 -Process aerie` or `-Process chrome`. It sums the working set of every process with that name.

## FAQ

**Is this the official Bluesky app?** No. aerie is an independent open-source client. It is not affiliated with, endorsed by or sponsored by Bluesky PBC.

**Why an app password and not OAuth?** App passwords work against any PDS today and can be revoked individually. OAuth for native clients is on the list; the network layer sits behind a trait so it can be swapped in.

**Does it work with other servers?** The sign-in form has an optional server field for self-hosted PDSes. Reading goes through the account's own PDS and the Bluesky AppView.

**Can it post videos or generate link cards?** Not yet. Videos show their thumbnail and open in the browser, and link cards in other people's posts are shown, but a link you type is posted as a clickable link without a preview card.

**Will there be Mastodon support?** The UI only talks to a `Backend` trait and only sees its own model types, so another network can be added without touching the views. Nothing for Mastodon is written yet.

**Where is my data?** Settings and the account list are in your platform config directory (`AERIE_CONFIG_DIR` overrides it). Tokens are in the operating system credential store. See below.

## Security and privacy

- App passwords and session tokens are stored only in the operating system credential store (Windows Credential Manager, macOS Keychain, Secret Service on Linux) through the `keyring` crate. They are never written to the config file or to logs.
- The only servers aerie talks to are the ones needed to do what you ask: your account's PDS, the Bluesky AppView (`api.bsky.app` and `public.api.bsky.app`) and the image CDN (`cdn.bsky.app`) for pictures. There is no telemetry, no analytics and no update check.
- Pictures you attach are re-encoded locally before upload, which removes EXIF metadata such as GPS positions.
- Please create a dedicated app password for aerie and revoke it from Bluesky's settings if you stop using the app.

## Project layout

```
src/atproto/   hand-written XRPC client, identity resolution, sessions (the only Bluesky-specific code)
src/backend.rs the Backend trait the UI talks to
src/model.rs   the types the UI sees
src/app.rs     application state, background requests, optimistic updates
src/ui/        egui views
tests/         headless UI tests and fixtures (public official-account posts)
```

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
