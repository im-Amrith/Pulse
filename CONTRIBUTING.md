# Contributing to Pulse

Thanks for helping. Bug reports, ideas and pull requests are all welcome.

New here? Issues labelled [`good first issue`](https://github.com/im-Amrith/Pulse/labels/good%20first%20issue) are small and well-scoped, and [`help wanted`](https://github.com/im-Amrith/Pulse/labels/help%20wanted) ones are bigger pieces I'd love a hand with. Comment on an issue before you start, so two people don't build the same thing.

Everyone taking part is expected to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Reporting a bug

Open an [issue](https://github.com/im-Amrith/Pulse/issues/new/choose) and include:
- your OS (Windows 10/11 or macOS version) and the Pulse version (shown in Settings)
- what you did, what you expected and what happened
- a screenshot or short recording if it's visual

Please remove anything personal from screenshots (file paths, song titles, prompts, Wi-Fi names).

## Running from source

You need [Rust](https://rustup.rs) (stable) and [Node.js](https://nodejs.org) **22** or newer (see [Build it yourself](README.md#build-it-yourself) for the platform tools).

```bash
npm ci
npm start      # builds and runs Pulse from the source folder
npm test       # page tests (Node) and app tests (cargo test)
```

## Pull requests

The [pull request template](.github/pull_request_template.md) has a short checklist. In short:

- Keep each PR to one change, and say what it does and how you tested it (Windows, macOS or both).
- Run `npm test` before you push. Add a Rust test next to the code when you change `hub.rs`, `claude_config.rs` or other app logic, and a test in `test/` for page logic.
- Match the surrounding style: plain JavaScript in the page with no build step and no framework; small, readable Rust in `src-tauri/`. New crates need a good reason, since every one ships to every user. Run `cargo fmt` if you like, but keep diffs focused.
- UI changes: include a before/after screenshot, and check both the folded pill and the unfolded panel.
- Anything that touches `~/.claude/settings.json` must keep Disconnect removing only Pulse's own entries.
- Privacy: Pulse must not send data anywhere new without the user turning it on. If your change adds a network call, call it out in the PR.

## Releases

Only the maintainer makes releases. Pushing a `v*` tag runs `.github/workflows/windows.yml` and `mac.yml`, which build the Windows zip and the Mac `.dmg` on GitHub's machines and upload them as workflow artifacts. They're checked by hand, then published to [Pulse-releases](https://github.com/im-Amrith/Pulse-releases/releases). Notable changes go in [CHANGELOG.md](CHANGELOG.md) under **Unreleased**.

## Project layout

See [How it works](README.md#how-it-works) in the README.

By contributing, you agree that your contributions are licensed under the [MIT License](LICENSE.txt).
