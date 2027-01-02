<div align="center">

<img width="256" height="256" alt="icon" src="https://github.com/user-attachments/assets/0c98574b-4072-4580-903b-e90f1eab40af" />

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

<img width="480" height="270" alt="2027-01-01 13-38-38_2" src="https://github.com/user-attachments/assets/63cff937-2a06-4690-8fab-9202ca945659" />

- Bop along to music, perk up at notifications and wink when you copy
- Watch you type, and worry when you delete a lot
- Get hungry when you drag files over them, then gulp them down
- React to the charger, low battery and finished timers
- Fall asleep when you're away and welcome you back

Choose **Lively**, **Calm** or **Still** in Settings.

## Features

### Media
Controls any player that reports to Windows, with album art, seeking, volume, matching colors and synced lyrics.

<img width="722" height="327" alt="Screenshot 2027-01-01 155202" src="https://github.com/user-attachments/assets/d4bc8867-c334-459f-a263-9e03c20db732" />
<img width="712" height="321" alt="Screenshot 2027-01-01 154933" src="https://github.com/user-attachments/assets/e6aeec5c-c289-4936-aa54-404b44d36aa1" />


### Tools
System monitor, clipboard history, notes, timer and stopwatch, calculator, eyedropper and screen drawing across all monitors.

<img width="720" height="330" alt="Screenshot 2027-01-01 155254" src="https://github.com/user-attachments/assets/af8e48d6-2631-4573-bd6f-fa73e7faf693" />
<img width="716" height="437" alt="Screenshot 2027-01-01 155307" src="https://github.com/user-attachments/assets/376c7a49-f491-4259-af37-2382303fdf2c" />
<img width="727" height="440" alt="Screenshot 2027-01-01 155354" src="https://github.com/user-attachments/assets/acb1342d-7885-419f-b854-a93ce14b68a9" />
<img width="722" height="325" alt="Screenshot 2027-01-01 155407" src="https://github.com/user-attachments/assets/aaf2dfe5-8345-410e-8e4b-053121848e04" />
<img width="718" height="327" alt="Screenshot 2027-01-01 155420" src="https://github.com/user-attachments/assets/fd6050e6-f39e-422c-ae34-c46607b904e8" />


### Alerts
Windows notifications stacked by app, with privacy mode, per-app mute and an option to hide native popups.

<img width="263" height="67" alt="Screenshot 2027-01-01 155809" src="https://github.com/user-attachments/assets/fa37f32f-838e-4977-890c-3307592fd059" />

### Shelf
Drag files or folders onto the island to pin them, then open them or show them in Explorer later.

<img width="902" height="325" alt="Screenshot 2027-01-01 155933" src="https://github.com/user-attachments/assets/3b14e415-5b9d-4ddd-9e22-23100671e5fe" />


### Calendar and To-do
A month view with Indonesian national holidays and date notes. Type tasks like `Pay rent friday` or `Call mom today 2pm`, and timed tasks remind you before they're due.

<img width="727" height="440" alt="Screenshot 2027-01-01 160203" src="https://github.com/user-attachments/assets/07e55de0-2b19-451d-9573-8d28bd7b9959" />
<img width="896" height="327" alt="Screenshot 2027-01-01 160256" src="https://github.com/user-attachments/assets/2530d0e8-e24c-48ea-92d0-eaacae86885d" />

### Weather and Screen time
Current, hourly and 5-day forecasts, plus time spent per app by day, week or month.

<img width="897" height="325" alt="Screenshot 2027-01-01 160333" src="https://github.com/user-attachments/assets/64a404b2-76b8-464c-953d-7a8309f46875" />
<img width="902" height="435" alt="Screenshot 2027-01-01 160401" src="https://github.com/user-attachments/assets/12d78c39-4b6a-481e-aebd-6d836711b833" />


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
