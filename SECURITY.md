# Security Policy

## Supported versions

Belovyn is maintained on the latest release only. Security fixes are shipped in new `.msi` releases on the [Releases page](https://github.com/ahmadbisry-1626/belovyn/releases/latest) and picked up by **Settings > About**.

## Reporting a vulnerability

Please do not report security vulnerabilities in public GitHub issues.

Instead, submit a private report through the **Security > Advisories** tab on the [Belovyn GitHub repository](https://github.com/ahmadbisry-1626/belovyn).

Include:

- The Belovyn version and Windows version you tested on
- A short description of the issue and its impact
- Steps to reproduce it (or a proof of concept)

You can expect an initial response as soon as the maintainer can review the report, and a fix or status update once it has been verified.

## Security scope and notes

Things worth knowing about how Belovyn handles data today:

- Local data in `%APPDATA%\Belovyn` (notes, clipboard history, shelf, screen time, and to-do items) and `HKCU\Software\Belovyn` (settings, weather city, and calendar notes) is stored unencrypted.
- Notification text is kept in memory only.
- Clipboard entries flagged as private by source apps are skipped, and clipboard history can be turned off in Settings.
- Windows releases are not code signed yet, so SmartScreen may show a warning during installation.
- Network requests are limited to Open-Meteo (weather and city search), ipwho.is (automatic location when no city is chosen), LRCLIB (synced lyrics), and GitHub Releases (`api.github.com` for update checks).
