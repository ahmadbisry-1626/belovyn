# Accessibility

Belovyn aims to stay usable across different display setups and comfort preferences on Windows 10 and 11.

## Current features and controls

- **Eye motion settings:** You can set the notch eyes to **Lively**, **Calm**, or **Still** in Settings if constant movement is distracting.
- **Global shortcut:** Press `Ctrl` + `Alt` + `B` to show or hide the island at any time.
- **Screen drawing shortcuts:** Drawing tools support keyboard shortcuts (`P`, `H`, `E`, `L`, `A`, `R`, `O`, `1` to `3`, `Shift`, `Ctrl+Z`, `Ctrl+Y`, and `Esc`).
- **Notification privacy:** Privacy mode hides notification contents when you do not want text displayed at the top of the screen.
- **Per-monitor DPI:** Belovyn renders with Direct2D and DirectWrite and supports Windows DPI scaling.

## Known gaps

Because Belovyn is built as a custom Win32 and Direct2D interface rather than standard Windows controls, some accessibility features are still incomplete:

- Full screen reader (UI Automation) labeling and focus trees are not yet implemented.
- Hovering over the top notch is currently the primary way to expand the island; full keyboard navigation across tabs is still limited.
- Color themes and contrast overrides beyond the built-in dark appearance are limited.

## Feedback

If something in Belovyn is hard to read, trigger, or navigate, please open an issue on the [Belovyn GitHub repository](https://github.com/ahmadbisry-1626/belovyn) describing your setup (Windows version, display scaling, or assistive tool) and what got in the way.
