# Belovyn

A lightweight dynamic island for Windows. It sits at the top of your screen as a small notch with a pair of eyes, and expands on hover into a clean dashboard of tools, media, notifications, calendar and weather.

Built with Tauri 2, React and Rust. No account, no cloud, no tracking.

<!-- Add screenshots or a short GIF here: collapsed notch, expanded island, notification alert -->

## Features

**Notch**
- Collapsed notch with animated eyes that react to music and notifications
- Shows the current lyric line or song title while music plays
- Widens with a green glow when a notification arrives
- Optional flush mode with a flat top edge, like a real notch

**Tools**
- System monitor (CPU, memory, network, storage)
- Clipboard history (text and images)
- Quick notes
- Timer and stopwatch, with an alert in the notch when time is up
- Calculator (basic and scientific)
- Screen eyedropper with a magnifier
- Draw on screen

**Media**
- Controls for whatever is playing (Spotify, browsers, and other apps that report to Windows)
- Album art, progress, volume and synced lyrics
- The island tints itself to the album color

**Alerts**
- Mirrors your Windows notifications into the island
- Optional: hide the native Windows popups so notifications only appear in the island
- Per-app mute, privacy mode (hide message text in the notch), unread dot, clear all

**Shelf**
- Drag files or folders onto the island to pin them, then open or reveal them later

**Calendar**
- Month view with holidays computed offline (fixed, Easter based, Islamic and Chinese calendars)

**Weather**
- Current conditions, hourly and 5 day forecast
- City search, optional first-run detection, °C and °F

**Settings**
- Launch at startup, hover delay, top offset, screen selection
- 12h or 24h time, week start, alert duration
- Eyes (lively, calm, still), glow, animations, lyrics in the notch

## Requirements

- Windows 10 or 11
- Microsoft Edge WebView2 Runtime (already installed on Windows 11 and most Windows 10 machines)

## Install

Download the latest installer from the Releases page and run it.

To build it yourself:

```bash
git clone <your-repo-url>
cd belovyn
npm install
npm run tauri build
```

The installer ends up in `src-tauri/target/release/bundle/`.

For development:

```bash
npm run tauri dev
```

You need Node.js 20 or newer and the Rust toolchain.

## Usage

- Move the cursor over the notch to expand it, move away to collapse it.
- Use the gear icon in the expanded header for settings.
- Press **Ctrl+Alt+B** to hide or show the island from anywhere. The same option is in the tray menu.
- Right-click the tray icon to quit.

## Privacy

Belovyn works locally. It has no accounts, no analytics and no telemetry. Here is exactly what it touches.

**What it reads on your PC**
- **Windows notifications**, through the official notification listener API. Windows asks for your permission. Notification text stays in memory and is never saved to disk or sent anywhere.
- **Clipboard**, to build the clipboard history. Stored locally.
- **Currently playing media**, through the Windows media session API.
- **Files you drop on the Shelf**, only their paths, names and icons.

**What it saves**
- Your settings, notes, clipboard history, shelf items and weather cache are stored locally in the app's WebView storage on your PC.

**Network requests**
- `api.open-meteo.com` and `geocoding-api.open-meteo.com` for weather and city search
- `ipwho.is` once, on first run, to guess your city (you can change it any time)
- A lyrics service for synced lyrics, which receives the song title and artist

Nothing else leaves your computer.

**What it changes on your PC**
- If you turn on **Hide Windows popups**, Belovyn sets `ShowBanner = 0` for each app under  
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\<app>`  
  It saves each app's original value under `HKCU\Software\Belovyn\BannerBackup` and restores everything when you turn the option off or quit Belovyn.
- If you turn on **Launch at startup**, it adds a startup entry for the current user.
- The eyedropper temporarily replaces the mouse cursor and restores it when you finish.

### If Windows popups stay hidden

This can happen if Belovyn is force-killed while the option is on. Fixes, easiest first:

1. Start Belovyn again and turn **Hide Windows popups** off. It restores everything.
2. Or in Windows go to **Settings > System > Notifications**, open the app and turn **Show notification banners** back on.
3. Or delete the `BannerBackup` values after setting each app's `ShowBanner` back to `1` in the registry path above.

## Known limitations

- The first notification from an app Belovyn has never seen still shows the native popup. After that it is hidden.
- Apps that do not use standard Windows toast notifications cannot be mirrored.
- Replying to a message from the island is not possible, Windows does not expose notification actions to listeners.
- Islamic holiday dates come from the Umm al-Qura calendar and can differ by one day from official local announcements. Nyepi and Vesak are not included because they have no formula.
- Windows only.

## Tech stack

- [Tauri 2](https://tauri.app) and Rust
- React, TypeScript, Vite
- Plain CSS animations, no animation library
- Weather by [Open-Meteo](https://open-meteo.com)
- Icons by [Lucide](https://lucide.dev)
- Font: Fredoka

## Credits

Weather data by Open-Meteo (CC BY 4.0).

## License

Choose a license and add it here (MIT is a common choice for a project like this).
