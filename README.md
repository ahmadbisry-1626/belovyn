<div align="center">

<img width="100" alt="Belovyn icon" src="https://github.com/user-attachments/assets/698400ab-1153-4453-95a3-02c39e2cec11" />

# Belovyn

**A dynamic island for Windows, with a pair of eyes that live in it.**

Music, notifications, files, tools and more, one hover away.

<a href="https://github.com/ahmadbisry-1626/belovyn/releases/latest">
  <img src="https://img.shields.io/badge/Download_for_Windows-7C5CBF?style=for-the-badge" alt="Download for Windows">
</a>

<br><br>

![Latest release](https://img.shields.io/github/v/release/ahmadbisry-1626/belovyn?color=7C5CBF)
![Platform](https://img.shields.io/badge/Windows-10_%7C_11-7C5CBF)
![Built with Rust](https://img.shields.io/badge/built_with-Rust-7C5CBF)

<img width="480" height="270" alt="2027-01-01 13-38-38_1" src="https://github.com/user-attachments/assets/9bc4cf66-372c-4a40-a071-b9a9c670a99e" />

</div>

## Why Belovyn

- **Fully native:** Rust, Win32 and Direct2D, with no WebView
- **Private:** no account, analytics or telemetry
- **Alive:** the eyes follow your cursor and react to what you do

## The eyes

<div align="center">

<img width="480" height="270" alt="2027-01-01 13-38-38_2" src="https://github.com/user-attachments/assets/63cff937-2a06-4690-8fab-9202ca945659" />

</div>

- Bop along to music, perk up at notifications and wink when you copy
- Watch you type, and worry when you delete a lot
- Get hungry when you drag files over them, then gulp them down
- React to the charger, low battery and finished timers
- Fall asleep when you're away and welcome you back

Choose **Lively**, **Calm** or **Still** in Settings.

## Features

### Media
Controls any player that reports to Windows, with album art, seeking, volume, matching colors and synced lyrics.

<img width="9192" height="4144" alt="Screenshot 2027-01-01 200013@2x" src="https://github.com/user-attachments/assets/526ea5d4-b63c-4660-9611-7190ced73c5c" />
<img width="9220" height="4200" alt="Screenshot 2027-01-01 200027@2x" src="https://github.com/user-attachments/assets/63e962ef-a7f3-4605-8f7f-7e0907fe78b7" />



### Tools
System monitor, clipboard history, notes, timer and stopwatch, calculator, eyedropper and screen drawing across all monitors.

<img width="8197" height="3791" alt="Screenshot 2027-01-01 201121" src="https://github.com/user-attachments/assets/c16b82f2-7bdd-4468-9fbc-208747c13b1f" />
<img width="7272" height="8298" alt="Frame 2" src="https://github.com/user-attachments/assets/e34acff8-fc14-4d26-bda5-94e2e03f9567" />
<img width="14544" height="13328" alt="Frame 2@2x" src="https://github.com/user-attachments/assets/a7a6e538-f39e-4c54-89fd-4e7faa6f00d5" />

### Alerts
Windows notifications stacked by app, with privacy mode, per-app mute and an option to hide native popups.

<img width="14544" height="13328" alt="Alert" src="https://github.com/user-attachments/assets/432091a9-8fec-4584-8088-ec56f1082f88" />

### Shelf
Drag files or folders onto the island to pin them, then open them or show them in Explorer later.

<img width="10892" height="4121" alt="Screenshot 2027-01-01 204501" src="https://github.com/user-attachments/assets/23f97126-16fc-4bbb-bcc9-fad0ad8ddaee" />

### Calendar and To-do
A month view with Indonesian national holidays and date notes. Type tasks like `Pay rent friday` or `Call mom today 2pm`, and timed tasks remind you before they're due.

<img width="9016" height="5250" alt="Screenshot 2027-01-01 204625" src="https://github.com/user-attachments/assets/739425e8-3900-4042-a968-c546d32b25c1" />
<img width="10892" height="4066" alt="Screenshot 2027-01-01 213626" src="https://github.com/user-attachments/assets/c9603e52-eb93-4c7f-8cc0-3f87dd3c5623" />

### Weather and Screen time
Current, hourly and 5-day forecasts, plus time spent per app by day, week or month.

<img width="10802" height="5341" alt="Screenshot 2027-01-01 214427" src="https://github.com/user-attachments/assets/e4131c13-6cd3-42ea-a8e1-04184fd98877" />
<img width="10802" height="4096" alt="Screenshot 2027-01-01 213727" src="https://github.com/user-attachments/assets/edeb54b2-f7ba-4e14-ad68-42265b486bc9" />

## Installation

1. Download the `.msi` from the [latest release](https://github.com/ahmadbisry-1626/belovyn/releases/latest).
2. Run it. If SmartScreen appears, click **More info**, then **Run anyway** (the installer isn't code signed yet).
3. Open **Belovyn** from the Start menu.

Updates are available in **Settings > About**.

## Usage

| Action | How |
| --- | --- |
| Open the island | Hover over the notch |
| Show or hide | `Ctrl` + `Alt` + `B` |
| Settings | Gear icon or tray menu |
| Change volume | Scroll on the Media tab |
| Quit | Right-click the tray icon |

<details>
<summary><b>Drawing shortcuts</b></summary>

| Key | Action |
| --- | --- |
| `P` / `H` / `E` | Pen / Highlighter / Eraser |
| `L` / `A` | Line / Arrow |
| `R` / `O` | Rectangle / Ellipse |
| `1` `2` `3` | Line thickness |
| `Shift` | Straight angles, squares and circles |
| `Ctrl+Z` / `Ctrl+Y` | Undo / Redo |
| `Esc` | Close |

</details>

## Privacy

### Stored on your PC

Data is stored unencrypted.

| Data | Location |
| --- | --- |
| Notes, clipboard history, shelf, screen time, to-do | `%APPDATA%\Belovyn` |
| Settings, weather city, calendar notes | `HKCU\Software\Belovyn` |

Notification text stays in memory only. Clipboard content marked private by apps is skipped, and clipboard history can be turned off.

### Network requests

| Service | Used for | Receives |
| --- | --- | --- |
| `api.open-meteo.com` | Forecast | Coordinates |
| `geocoding-api.open-meteo.com` | City search | Search text |
| `ipwho.is` | Automatic location, if no city is picked | IP address |
| `lrclib.net` | Synced lyrics | Song title and artist |
| `api.github.com` | Update check | IP address |

### Changes to Windows

- **Hide Windows popups** sets `ShowBanner = 0` per app under `HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings`. Original values are restored when you turn it off or quit.
- **Launch at startup** adds a startup entry for your user.

If popups stay hidden after a force close, start Belovyn and turn the option off, or re-enable banners in **Windows Settings > System > Notifications**.

## Known limitations

- The first notification from a new app may still show the native popup.
- Apps without standard Windows notifications can't be mirrored.
- You can't reply to messages from the island.
- Islamic holidays can differ by a day from official announcements. Nyepi and Vesak aren't included.
- Lyrics appear only when LRCLIB has synced lyrics.

## Build from source

Requires [Rust](https://rustup.rs) 1.88+ and Visual Studio Build Tools with **Desktop development with C++**.

```bash
git clone https://github.com/ahmadbisry-1626/belovyn
cd belovyn
cargo build --release
```

To build the installer, install [WiX Toolset v3](https://github.com/wixtoolset/wix3/releases), then:

```bash
cargo install cargo-wix
cargo wix
```

## Credits

- Weather data by [Open-Meteo](https://open-meteo.com) (CC BY 4.0)
- Lyrics by [LRCLIB](https://lrclib.net)
- Location lookup by [ipwho.is](https://ipwho.is)
- Font: [Baloo 2](https://fonts.google.com/specimen/Baloo+2) (SIL Open Font License)

## Contributing and policies

- [Contributing](CONTRIBUTING.md)
- [Code of conduct](CODE_OF_CONDUCT.md)
- [Security policy](SECURITY.md)
- [Accessibility](ACCESSIBILITY.md)

## License

Belovyn is licensed under the [MIT License](LICENSE).
