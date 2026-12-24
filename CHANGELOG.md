# Changelog

All notable changes to Pulse. Downloads and the full release notes are on [Pulse-releases](https://github.com/im-Amrith/Pulse-releases/releases).

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and Pulse uses [semantic versioning](https://semver.org/).

## [Unreleased]

## [0.3.0] - 2026-12-24

### Added
- **Parallel sessions.** When several Claude Code chats or terminals run at once, the Claude page shows a tab for each one, with a dot for its state, and the folded pill shows how many are live. Sessions in the same folder are numbered in the order they started ("aurora-web 1", "aurora-web 2"). Home sums them up, and each permission card names its session. The page stays on the session you picked until you switch, and only a session that needs you takes over.

- A Settings toggle to hide CPU and memory use in the panel header. It is on by default.
- Windows release zips are built on GitHub Actions (`.github/workflows/windows.yml`) when a `v*` tag is pushed, like the Mac build. Releases are still checked and published by hand.

### Changed
- **Pulse is now a Rust app built with [Tauri](https://tauri.app) instead of Electron.** It uses the web view that's already on your system (WebView2 on Windows, WebKit on macOS) instead of shipping Chromium. On Windows it uses about 74 MB with the island folded, down from about 280–315 MB. The Windows download is about 2 MB. The island page and its features are the same. Your settings, history and Claude Code connection carry over; on first start Pulse quietly points the hooks at its new executable.
- Windows: now playing and volume are read inside Pulse, so the separate media helper (and the PowerShell fallback) are gone.
- The status line and the reply hook now run Pulse's own executable (`--pulse-status`, `--pulse-reply`) instead of Node scripts.

### Not carried over yet
- Running timers, the stopwatch and a focus session in progress start fresh after updating from 0.2.x. The page kept them in Electron's browser storage. Notes, reminders, settings and history do carry over.
- Clicking a notification no longer opens the island (Tauri's notifications can't report clicks yet). The update notification now says to open Settings instead.
- The demo recording mode (`npm run film`) was part of the Electron app and is gone for now.

### Fixed
- macOS: a request to the hook server with a wrong token sometimes got a dropped connection instead of a clear refusal.
- Plan note and reminder checkboxes now support Tab, Space and Enter, announce their item, and keep keyboard focus after toggling.

## [0.2.2] - 2026-11-04

### Fixed
- **Mac:** the RAM figure in the header showed about 99% even when plenty of memory was free. `os.freemem()` counts macOS file cache as used memory. Pulse now reads `vm_stat` and counts app memory, wired and compressed memory, the way Activity Monitor does.

### Changed
- Pulse's source code is public under the [MIT License](LICENSE.txt), with a README, contributing guide, security policy, issue templates and CI on Windows, macOS and Linux.

## [0.2.1] - 2026-11-04

### Changed
- **Windows:** music and volume now go through a small native helper (`src/native/PulseMedia.cs`, about 12 KB, compiled with the C# compiler that ships with Windows) instead of a PowerShell bridge. The bridge uses about 19 MB of memory instead of about 90 MB, and Pulse uses about 315 MB right after launch, down from about 530 MB. PowerShell is still the fallback when the helper is missing.
- The island's shadow and glow are softer and cheaper to draw, which lowers graphics memory.
- The eyes follow the cursor with fewer updates: positions are clamped and snapped, so far-away or tiny mouse moves send nothing.

## [0.2.0] - 2026-11-04

### Added
- **macOS** (one universal download for Apple Silicon and Intel): the island hangs around the notch, lives in the menu bar, works over full-screen apps and opens with `Cmd+Alt+P`. Music controls work with Spotify and Apple Music. Built on GitHub Actions (`mac.yml`).
- **Windows:** a Start menu shortcut, so searching "Pulse" opens it.
- If you move Pulse to another folder, it reconnects to Claude Code by itself.

### Changed
- Your colour theme applies from the very first frame and is saved instantly.
- Updated Terms of Use (Pulse asks you to agree once after updating).

### Fixed
- Error messages clear after a few seconds or when you change page, instead of staying on screen.
- Project and file names show correctly whichever path style (Windows or POSIX) Claude Code reports.

## [0.1.0] - 2026-11-04

First public release, for Windows 10 and 11 (64-bit).

### Added
- A living island at the top of the screen that follows Claude Code through hooks: the current step, a diff of the code being edited, permission requests you can allow or deny, and a chime when it's done.
- Pages: Music with synced lyrics, Plan (notes, reminders, calendar), Time (focus, timers, stopwatch), Launcher, Tray with a Downloads watcher and phone transfer by QR code, Clipboard and Ask Pulse.
- Six colour themes plus custom colours.
- An update check against the public releases repo.

[Unreleased]: https://github.com/im-Amrith/Pulse/compare/1834e8b...HEAD
[0.3.0]: https://github.com/im-Amrith/Pulse-releases/releases/tag/v0.3.0
[0.2.2]: https://github.com/im-Amrith/Pulse-releases/releases/tag/v0.2.2
[0.2.1]: https://github.com/im-Amrith/Pulse-releases/releases/tag/v0.2.1
[0.2.0]: https://github.com/im-Amrith/Pulse-releases/releases/tag/v0.2.0
[0.1.0]: https://github.com/im-Amrith/Pulse-releases/releases/tag/v0.1.0
