# Contributing to Belovyn

Thanks for taking an interest in Belovyn. Bug reports, small fixes, UI tweaks, and documentation updates are all welcome.

## Before you open a pull request

If you plan a larger feature or change how the notch behaves, open an issue first so we can talk through whether it fits the project. Belovyn tries to stay native, lightweight, and free of WebView dependencies.

## Development setup

You need:

- Windows 10 or 11
- [Rust](https://rustup.rs) 1.88 or newer (the crate uses Rust 2024 edition)
- Visual Studio Build Tools with **Desktop development with C++**

Clone the repo and run a debug build:

```bash
git clone https://github.com/ahmadbisry-1626/belovyn
cd belovyn
cargo run
```

For a release build:

```bash
cargo build --release
```

To build the `.msi` installer (defined in `wix/main.wxs`), install [WiX Toolset v3](https://github.com/wixtoolset/wix3/releases) and `cargo-wix`:

```bash
cargo install cargo-wix
cargo wix
```

## Project layout

Most modules live directly under `src/`:

- `main.rs`, `notch.rs`, `header.rs`, `ui.rs`, `controls.rs`: main window, layout, and rendering helpers
- `eyes.rs`, `fx.rs`: eye animations and visual effects
- `media.rs`, `media_page.rs`, `lyrics.rs`, `lyrics_view.rs`: Windows media controls and LRCLIB synced lyrics
- `notifs.rs`, `notif_page.rs`, `banners.rs`: notification listener and popup hiding
- `tools.rs`, `sysmon.rs`, `gpu.rs`, `clipboard.rs`, `notes.rs`, `timers.rs`, `calculator.rs`, `eyedropper.rs`, `draw.rs`, `pen.rs`: built-in utilities
- `shelf.rs`, `dragdrop.rs`: pinned files and drag-and-drop handling
- `calendar.rs`, `todo.rs`, `weather.rs`, `screentime.rs`, `screen_page.rs`: calendar, tasks, weather, and screen time
- `settings.rs`, `prefs.rs`, `tray.rs`, `update.rs`: settings window, registry storage, tray icon, and GitHub update check

## Reporting bugs

When opening an issue, please include:

- Your Windows version (10 or 11) and Belovyn version (shown in **Settings > About**)
- What you expected to happen and what actually happened
- Steps to reproduce the problem
- A screenshot or screen recording if it is a visual or animation bug

## Pull request guidelines

- Keep changes focused on one fix or feature per pull request.
- Run `cargo build` and check that the app starts cleanly on Windows before submitting.
- Avoid adding large dependencies when Win32 or the existing `windows` crate already covers what you need.
- Do not add analytics, telemetry, or unexpected network requests.
- Write clear commit messages explaining what changed and why.

By contributing, you agree that your work will be licensed under the [MIT License](LICENSE).
