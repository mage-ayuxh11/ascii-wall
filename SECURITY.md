# Security Policy

## Reporting a Vulnerability

If you discover a security vulnerability in ASCII Wall or ASCII Wall Studio, please report it privately rather than opening a public issue:

- **GitHub Private Vulnerability Reporting:** Use the **Security → Advisories → Report a vulnerability** form on `https://github.com/mage-ayuxh11/ascii-wall/security/advisories/new`.
- Include reproduction steps, affected OS/desktop environment (Linux Wayland, KDE Plasma 6, or Windows 10/11), and any relevant logs or proof-of-concept details.

We will acknowledge reports promptly and coordinate a fix before public disclosure.

## Privacy & Network Guarantees

- **Zero Telemetry:** ASCII Wall and ASCII Wall Studio collect no analytics, crash telemetry, or usage metrics.
- **Explicit & Optional Network Access Only:** Community packs fetch strictly over HTTPS from `raw.githubusercontent.com`, `api.github.com`, and `github.com` with redirect host verification and download size limits. Optional update checks only query GitHub's public releases API (`https://api.github.com/repos/mage-ayuxh11/ascii-wall/releases/latest`, at most once per 24 hours, with zero tracking/telemetry) and can be disabled in Settings.
- **Local Subprocess Safety:** Media tools (`ffmpeg`/`ffprobe`), system power utilities, and external GitHub links are invoked directly with explicit argument vectors (no shell interpolation via `sh -c` or `cmd /C`).
