---
title: "Moving Pulse from Electron to Tauri: 315 MB to 74 MB"
published: false
description: "Pulse 0.3 swaps Electron for Tauri and Rust. The island page stayed the same; the app around it now uses about 74 MB on Windows and 47 MB on a Mac. What changed, what it cost, and how the numbers were measured."
tags: rust, tauri, electron, performance
canonical_url: https://pulse-bot.dev/blog/electron-to-tauri/
cover_image: https://pulse-bot.dev/assets/og.jpg
---

Pulse 0.3 is a Rust app built with Tauri. The island you see is the same HTML, CSS and JavaScript as before. What changed is everything around it, and that took memory on Windows from about 315 MB to about 74 MB.

Pulse is a small island that hangs from the top of your screen. It shows what Claude Code is doing, lets you allow or deny its requests, and keeps music, timers and notes one hover away. Up to 0.2.2 it was an Electron app, and it used about **315 MB** of memory right after launch on Windows. I’d already [cut it down from 530 MB](https://pulse-bot.dev/blog/electron-memory-530-to-315/), and said then that the rest was the price of Electron.

0.3 stops paying that price. It’s built with [Tauri](https://tauri.app): a Rust program that shows the island in the web view already built into the system (WebView2 on Windows, WebKit on macOS), instead of shipping its own copy of Chromium and Node.

## What stayed the same

The island itself. Everything you look at and click is still the page in `src/renderer`: the same HTML, CSS and plain JavaScript, with no framework and no build step. The page used to talk to Electron through a preload script. Now a small `bridge.js` gives it the same `window.pulse` object on top of Tauri’s `invoke`. The rest of the page didn’t need to know.

Your data stays too. Pulse keeps settings, notes, reminders, history and its hook token in the same folder as before, so updating doesn’t disconnect Claude Code or lose your notes. The one exception is running timers, the stopwatch and the focus session. The page kept those in its own browser storage, so they start fresh.

## What moved to Rust

Everything that used to run in Electron’s Node process now lives in `src-tauri/src`:

- **The hook server** (`hub.rs`). It still listens on 127.0.0.1 and checks a per-install token in constant time. It still holds a permission request open until you click. Each held request is now a one-shot channel that your Allow or Deny completes.
- **Music and volume on Windows** (`media.rs`). 0.2.1 moved these from PowerShell into a separate 12 KB C# helper. Now Pulse calls the same Windows media and Core Audio APIs itself, so there’s no extra process at all.
- **CPU, RAM and Wi-Fi**, the downloads shelf, clipboard history, the phone transfer server and its QR code, lyrics and the update check. For HTTPS, Pulse uses the system’s own TLS (SChannel on Windows, Secure Transport on macOS) instead of shipping one.

## The hook commands got much lighter

Two of Pulse’s Claude Code hooks are commands, not HTTP calls: the status line, and a background Stop hook that lets you reply to Claude from the island. In the Electron version, both started the _whole Electron executable_ in Node mode (`ELECTRON_RUN_AS_NODE`), so people didn’t need Node installed. That worked, but it meant booting a large runtime every time Claude Code refreshed the status line.

Now Claude Code runs `Pulse --pulse-status` and `Pulse --pulse-reply`. The executable checks for those flags first thing, talks to the island over one local HTTP request, and exits, without ever creating a window. The first time 0.3 starts, it swaps the old Node commands in your Claude Code settings for the new ones and leaves everything else alone.

## The one hard part: clicking through the window

The island’s window is much bigger than the island, so it has room to unfold. When it’s folded, clicks next to the pill have to reach whatever is underneath. Electron has `setIgnoreMouseEvents(true, { forward: true })`: the window ignores clicks but still gets mouse moves, so the page knows when you hover over the pill.

Tauri can ignore clicks, but it doesn’t forward mouse moves. So Pulse does it the other way round. The page tells Rust where the visible island is, working it out from the island’s CSS `clip-path`, which is how it changes shape. Rust checks the cursor every 80 ms. When the cursor is over the island, the window takes the mouse. When it leaves, clicks go through again. Checking a point against a rectangle 12 times a second costs next to nothing.

## The numbers, honestly

Measured 8 seconds after launch, island folded, with nothing playing:

|  | Electron (0.2.2) | Tauri (0.3) |
| --- | --- | --- |
| Windows, memory | ~280–315 MB | ~74 MB |
| macOS, memory | not measured the same way | ~47 MB |
| Windows download | ~120 MB zip | ~2 MB zip |
| Mac download |  | ~6 MB dmg (Intel + Apple Silicon) |

Where those numbers come from:

- **Windows:** 74 MB is the private working set (what Task Manager’s Memory column shows) of Pulse and its six WebView2 processes, summed on a GitHub Actions Windows machine. Pulse itself is 10 MB, and the biggest WebView2 process is 24 MB. On my own PC, Task Manager showed the new version’s WebView2 group at 74 MB, next to the old Electron build at 279 MB.
- **macOS:** 47 MB is the `footprint` of Pulse (14 MB) plus its WebKit content (28 MB) and networking (5 MB) processes, on a GitHub Actions Mac.
- **The fine print:** counting memory that’s shared with the system, Windows reports 332 MB for the same processes. Much of that is the WebView2 runtime, which Edge and other apps also use, so it isn’t all Pulse’s. The Electron numbers come from Task Manager on a real PC, not the same script. The scripts are in `scripts/ci/`, and CI prints the numbers on every pull request, so you can check them yourself.

## What it cost

- **Clicking a notification no longer opens the island.** Tauri’s notification plugin can’t tell the app about the click yet.
- **The demo recording mode is gone** for now. It depended on Electron.
- **On macOS the island is a normal window** set to float above full-screen apps, instead of an Electron panel. It shows on every Space, but it may behave a little differently.
- **Contributors need Rust** as well as Node to build it. The page still needs no build step.
- **Linux** builds and starts now, but nobody has tried it on a real Linux desktop yet.

The builds still aren’t code-signed, so Windows and macOS will warn you the first time.

## What I took away

- **If your app is mostly a web page, the runtime is most of the memory.** Electron was the right way to ship the first version quickly. Keeping the page plain HTML, CSS and JavaScript with no framework is what made moving it cheap.
- **Count every process, not just yours.** WebView2 runs several processes, and Task Manager groups them under “WebView2 Manager”, not under your app.
- **Say which number you mean.** Private memory, working set and footprint can differ several times over for the same app, so this post says which one each number is.

The Rust code is in [`src-tauri`](https://github.com/im-Amrith/Pulse/tree/main/src-tauri), and the last Electron version is on the [`electron` branch](https://github.com/im-Amrith/Pulse/tree/electron). If you can make it lighter still, pull requests are very welcome.

---

*Originally published on the [Pulse blog](https://pulse-bot.dev/blog/electron-to-tauri/). Pulse is free and open source (MIT) for Windows and macOS: [github.com/im-Amrith/Pulse](https://github.com/im-Amrith/Pulse). It's an independent project for Claude Code, not affiliated with or endorsed by Anthropic.*
