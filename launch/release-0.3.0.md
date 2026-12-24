# Release notes: Pulse 0.3.0

Paste into the release on Pulse-releases. **Tag:** `v0.3.0` · **Title:** `Pulse 0.3.0: rebuilt in Rust, much lighter`

Files to attach (from the Windows build and Mac build runs on `main`, commit 1834e8b):
- `Pulse-win-x64.zip` (2.4 MB) from https://github.com/im-Amrith/Pulse/actions/runs/51640220537
- `Pulse-mac-universal.dmg` (about 6 MB) from https://github.com/im-Amrith/Pulse/actions/runs/51640223829

---

Pulse is rebuilt on Tauri and Rust. The island is the same, and it now uses a fraction of the memory: about **74 MB** on Windows (it was about 280–315 MB) and about 50 MB on a Mac. The Windows download is now 2.4 MB.

**New**
- **Parallel sessions:** run several Claude Code chats or terminals at once and each one gets its own tab in the island. The pill shows how many are running, and each permission card says which session it's for.
- A Settings switch to hide CPU and memory use in the header.

**Changed**
- Pulse now uses the web view that's already on your computer (WebView2 on Windows, WebKit on macOS) instead of shipping its own browser.
- Music and volume on Windows are read inside Pulse, with no separate helper.
- The Claude Code status line and reply hook now run Pulse itself, so Node.js is never needed. Pulse updates these hooks for you the first time 0.3.0 starts.

**Not carried over yet**
- Clicking a notification doesn't open the island.
- Running timers, the stopwatch and a focus session in progress start fresh when you update. Notes, reminders, settings, colours and history are kept.

**Install**
- **Windows:** unzip `Pulse-win-x64.zip` and open Pulse.exe. If Windows says it protected your PC, choose More info, then Run anyway. Pulse needs Microsoft Edge WebView2, which comes with Windows 11 and up-to-date Windows 10. If Pulse doesn't open on an older PC, install the [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/).
- **Mac:** open `Pulse-mac-universal.dmg` and drag Pulse to Applications. The Mac version isn't notarized by Apple yet, so the first time macOS will block it: open System Settings → Privacy & Security and choose Open Anyway.
- **Already using Pulse?** Quit it from the tray or menu bar, then replace it with this version (on Windows, unzip over the old folder or delete it first). If you had "Start at login" on, switch it off and on once in the tray menu so it opens the new version.

What changed under the hood, and how the memory was measured: [From Electron to Tauri](https://pulse-bot.dev/blog/electron-to-tauri/). Built on GitHub Actions from [im-Amrith/Pulse@1834e8b](https://github.com/im-Amrith/Pulse/commit/1834e8b764e566dc823638bf037e8503a1abd352).

Pulse is an independent project for Claude Code, not affiliated with or endorsed by Anthropic.

SHA-256
- Pulse-win-x64.zip: `86fdcd109222a16d64ab54422696b9815bfb0d4bd80e2b8bc75ef1687bd15af8`
- Pulse-mac-universal.dmg: `2a79254aa87b5984807c389d9c8468e3f6b776be2a9811baf34cd87beebd37df`
