# Fred TV

A desktop IPTV player: import your channels, films and series from an M3U playlist or an Xtream account, find anything with one search line, and watch in mpv.

This repository is a fork of [Fredolx/open-tv](https://github.com/Fredolx/open-tv) with a redesigned interface and faster search, import and playback. It is installed by building from source (below). The Microsoft Store, Flathub, AUR, App Store, Google Play and Docker builds are published by the original project and do not include the changes in this fork.

## Features

- Import from an M3U file, an M3U link or an Xtream login, with several sources at once
- One search line across everything, ranked, with typo correction
- Live events shown as events: live now, starting soon, and the feeds of one game as choices
- Home with what you were watching, your favourites and what is live for you
- Follow countries, sports and teams to decide what Live shows first
- Films and series as poster grids with an A to Z jump; duplicate versions grouped
- Programme guide with catch-up and reminders (Xtream)
- Record a channel, download a film
- Re-stream a channel to another device
- Custom channels and categories that you can share
- Fully usable with a keyboard or a TV remote

## Requirements

**To run**

- macOS 14 or later, Windows 10 or later, or a Linux distribution with a recent WebKitGTK. The interface needs a system webview at least as recent as Safari 17 or Chrome/Edge 119.
- `mpv`, `ffmpeg` and `yt-dlp` installed and on your path. mpv 0.42 or later is recommended; the cleaner player controls rely on it and older versions fall back to the stock ones.

```
brew install mpv ffmpeg yt-dlp              # macOS (Homebrew)
sudo dnf install mpv ffmpeg yt-dlp          # Fedora (needs RPM Fusion)
sudo zypper install mpv ffmpeg yt-dlp       # openSUSE
sudo pacman -Syu mpv ffmpeg yt-dlp          # Arch
sudo apt install mpv ffmpeg yt-dlp          # Debian/Ubuntu (use a backport for yt-dlp on older releases)
scoop install mpv ffmpeg yt-dlp             # Windows
```

**To build**

- [Node.js](https://nodejs.org) 22 or later, with npm
- [Rust](https://rustup.rs) (stable)
- The Tauri system dependencies for your platform:
  - macOS: Xcode Command Line Tools (`xcode-select --install`)
  - Windows: Microsoft C++ Build Tools and WebView2
  - Debian/Ubuntu:
    ```
    sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file \
      libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev libgtk-3-dev
    ```
  - Other distributions: see the [Tauri prerequisites](https://tauri.app/start/prerequisites/)

## Install

```
git clone https://github.com/anshulkc/iptv.git
cd iptv
npm ci
npm run build
```

The first build compiles every dependency and takes several minutes. When it finishes it prints where it wrote the app:

| Platform | Result |
|---|---|
| macOS | `src-tauri/target/release/bundle/macos/Fred TV.app` (and a `.dmg` beside it in `bundle/dmg/`) |
| Windows | an installer under `src-tauri\target\release\bundle\msi\` |
| Linux | `.deb`, `.rpm` or AppImage under `src-tauri/target/release/bundle/` |

On macOS, drag `Fred TV.app` into `/Applications`, replacing any older copy. The build does not install it for you.

Only macOS has been built and run for this fork so far. The Windows and Linux builds are untested.

## Update

Quit the app, then:

```
git pull
rm -rf .angular/cache
npm ci
npm run build
```

Install the new build over the old one as above. Always run the newest build: an older build may not open a database that a newer one has already upgraded.

## Run from source

For development, this starts the app with live reload:

```
npm ci
npm run tauri dev
```

Tests: `npm test -- --watch=false` for the interface, and `cargo test` inside `src-tauri` for the backend.

## Your data

Everything is stored locally in one database, including your sources and their logins:

| Platform | Location |
|---|---|
| macOS | `~/Library/Application Support/dev.fredol.open-tv/db.sqlite` |
| Linux | `~/.local/share/open-tv/db.sqlite` |
| Windows | `%APPDATA%\fredol\open-tv\data\db.sqlite` |

A new version upgrades the database the first time it starts, which can take a few seconds on a large catalog. To keep a way back, copy `db.sqlite` somewhere safe while the app is closed before you install an update. If files named `db.sqlite-wal` and `db.sqlite-shm` sit next to it, they belong to it.

## First run

1. Add a source: an Xtream login, a playlist link or a playlist file.
2. After the import, choose what you watch (countries, sports, teams). This only decides what Live shows first, can be skipped, and can be changed later in Settings. Search always covers everything.

## Keys

| Key | Action |
|---|---|
| Type anywhere, `/`, Ctrl/Cmd + K | Search |
| Arrow keys | Move |
| Enter | Play, or open details |
| Right / Left | Into the preview pane / back to the list |
| Hold Enter, Menu key, Shift + F10, right-click | Actions for the item |
| Esc, Backspace | Step back |

In the player window, the menu button (or a right-click on the picture) lists audio tracks, subtitles, picture shape, stream details and the player's own keyboard shortcuts.

## Settings worth knowing

- **Stream caching.** Turn it on if a slow connection or provider makes the stream pause often. Turn it off if the stream drops completely or you want lower delay.
- **Cleaner player controls.** On by default; turn it off to get mpv's stock controls. Your own mpv parameters always take priority.
- **Classic interface.** The previous interface is kept as a fallback under Settings > Advanced.

## Credits

Fred TV is created and maintained by [Fredolx](https://github.com/Fredolx). If you find it useful, consider supporting the original author through [GitHub Sponsors](https://github.com/sponsors/Fredolx) or [PayPal](https://paypal.me/fredolx); more options are listed in the [original README](https://github.com/Fredolx/open-tv#readme).

## Disclaimer

Fred TV is an independent open-source project created to provide a fast and powerful IPTV experience. The name "Fred TV" is used solely to represent this specific software and its purpose as described in the project documentation. Any other software, applications, or products bearing the same or similar name are unrelated to this project. Any resemblance to other software or applications is purely coincidental and unintended. We do not intend to cause confusion or imply affiliation with any other products or organizations that may share a similar name.
