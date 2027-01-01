# Belovyn

A dynamic island for Windows. It sits at the top of your screen as a small notch with a pair of eyes, and opens on hover into tools, music, notifications, files, screen time, calendar and weather.

Fully native: Rust, Win32 and Direct2D. No WebView, no account, no telemetry.

<!-- Add screenshots or a short GIF here: collapsed notch, Media tab, eyes reacting -->

## Features

### The eyes
They follow your cursor, blink, and react to what you're doing:

- Bop along to music, perk up at notifications, wink when you copy something
- Watch you type, and worry when you delete a lot
- Get hungry when you drag files over them, then gulp them down
- React to plugging in the charger, low battery and a finished timer
- Fall asleep when you're away, and welcome you back

Pick **Lively**, **Calm** or **Still** in Settings.

### Notch
- Shows the current lyric or song title while music plays
- Shows new notifications, running timers and the stopwatch
- Sits flush with the screen edge or floats below it

### Tools
- System monitor: CPU, memory, network and storage
- Clipboard history for text, links, code and images
- Notes with search and undo
- Timer and stopwatch with laps
- Calculator, basic and scientific
- Eyedropper with a magnifier (`Tab` changes the color format)
- Draw on screen, across all monitors

### Media
- Controls for any player that reports to Windows (Spotify, browsers and more)
- Album art, seeking and volume, with colors matched to the cover
- Synced lyrics, click a line to jump there

### Alerts
- Your Windows notifications inside the island, stacked by app
- Optionally hide the native Windows popups
- Privacy mode and per-app mute

### Shelf
- Drag files or folders onto the island to pin them
- Open them or show them in Explorer later

### Screen time
- Time spent per app for today, the last 7 days or the month
- Month heatmap, click a day for its details

### Calendar
- Month view with Indonesian national holidays, computed offline
- A note for any date, typed right on the island

### Weather
- Current conditions, the next hours and 5 days
- City search or rough automatic location, °C or °F

## Requirements

- Windows 10 or 11

## Build from source

You need:

- [Rust](https://rustup.rs) 1.88 or newer
- Visual Studio Build Tools with **Desktop development with C++** (includes the Windows SDK)

```bash
git clone -b native-prototype https://github.com/ahmadbisry-1626/belovyn
cd belovyn
cargo build --release
```

The app is a single file: `target/release/belovyn.exe`. For development, use `cargo run`.

## Usage

| Action | How |
| --- | --- |
| Open the island | Hover over the notch |
| Show or hide | `Ctrl` + `Alt` + `B` |
| Settings | Gear icon, or the tray menu |
| Change volume | Scroll on the Media tab |
| Quit | Right-click the tray icon |

### Drawing shortcuts

| Key | Tool |
| --- | --- |
| `P` / `H` / `E` | Pen / Highlighter / Eraser |
| `L` / `A` | Line / Arrow |
| `R` / `O` | Rectangle / Ellipse |
| `1` `2` `3` | Line thickness |
| `Shift` | Straight angles, squares and circles |
| `Ctrl+Z` / `Ctrl+Y` | Undo / Redo |
| `Esc` | Close |

## Privacy

Belovyn has no accounts, analytics or telemetry.

### Stored on your PC

Stored unencrypted:

| Data | Location |
| --- | --- |
| Notes, clipboard history, shelf, screen time | `%APPDATA%\Belovyn` |
| Settings, weather city, calendar notes | `HKCU\Software\Belovyn` |

Notification text is kept in memory only. Clipboard content that apps mark as private is skipped, and clipboard history can be turned off.

### Network requests

| Service | Used for | Receives |
| --- | --- | --- |
| `api.open-meteo.com` | Forecast | Coordinates |
| `geocoding-api.open-meteo.com` | City search | Your search text |
| `ipwho.is` | Automatic location, only if no city is picked | Your IP address |
| `lrclib.net` | Synced lyrics | Song title and artist |

### Changes to Windows

- **Hide Windows popups** sets `ShowBanner = 0` per app under `HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings`. The original values are backed up and restored when you turn it off or quit.
- **Launch at startup** adds a startup entry for your user.

#### If popups stay hidden

This can happen if Belovyn is force-closed. Start it again and turn **Hide Windows popups** off, or re-enable banners in **Settings > System > Notifications**.

## Known limitations

- The first notification from a new app may still show the native popup.
- Apps that don't use standard Windows notifications can't be mirrored.
- You can't reply to messages from the island.
- Islamic holidays can differ by a day from official announcements. Nyepi and Vesak are not included.
- Lyrics appear only when LRCLIB has synced lyrics for the song.

## Credits

- Weather data by [Open-Meteo](https://open-meteo.com) (CC BY 4.0)
- Lyrics by [LRCLIB](https://lrclib.net)
- Location lookup by [ipwho.is](https://ipwho.is)
- Font: [Baloo 2](https://fonts.google.com/specimen/Baloo+2) (SIL Open Font License)
