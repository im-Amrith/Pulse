# dev.to and Hashnode versions

Each file has dev.to front matter (`title`, `published: false`, `description`, 4 `tags`, `canonical_url`, `cover_image`).

- **dev.to:** New post → switch to the Markdown editor → paste the whole file, front matter included → preview → set `published: true` (or click Publish).
- **Hashnode:** New article → paste everything below the front matter → in the article settings, set **Canonical URL** (under "Are you republishing?") to the `canonical_url` value, add the cover image and 4 tags.

The `canonical_url` tells search engines the original is on pulse-bot.dev, so cross-posting doesn't count as duplicate content. Publish the pulse-bot.dev version first.

| File | Original |
| --- | --- |
| `claude-code-hooks-allow-button.md` | https://pulse-bot.dev/blog/claude-code-hooks-allow-button/ |
| `electron-memory-530-to-315.md` | https://pulse-bot.dev/blog/electron-memory-530-to-315/ |
| `mac-99-percent-ram.md` | https://pulse-bot.dev/blog/mac-99-percent-ram/ |
| `claude-code-notifications.md` | https://pulse-bot.dev/blog/claude-code-notifications/ |
| `electron-to-tauri.md` | https://pulse-bot.dev/blog/electron-to-tauri/ (publish only after 0.3.0 is released) |
