# Launch status

Where the Pulse launch stands: what's been done, what's waiting on you (Amrithesh), and what Claude does next.
Last updated: 24 December 2026 (0.3.0 update below; the rest is from 10 December). **Launch:** the X thread is out; the rest starts after 0.3.0 ([plan](plan.md#the-remaining-launch)).

(10 December:) pulse-bot.dev is live with the 60 fps promo; the website PR (#11, star button and blog) and this launch kit (#12) are still open.

> **Update, 24 December 2026: Pulse 0.3.0 (Tauri, Rust) is built and waiting for you to publish it.**
> - **Built:** both builds came from `main` (commit 1834e8b) on GitHub Actions, and both passed their smoke tests. Memory in that run was 77 MB on Windows and 51 MB on the Mac.
> - **Your step:** publish the release on Pulse-releases. Claude's session can't create releases or download build files. The notes, file links and checksums are in [release-0.3.0.md](release-0.3.0.md).
> - **Then:** tell Claude, who checks the release and merges the website PR ([#24](https://github.com/im-Amrith/Pulse/pull/24)). That deploys the site with version 0.3.0, the new download sizes and the new blog post.
> - **Posted so far:** only the X thread. Everything else follows [plan.md → The remaining launch](plan.md#the-remaining-launch).
> - **The Electron version** stays on the [`electron`](https://github.com/im-Amrith/Pulse/tree/electron) branch.

> **Testing on a Mac:** Amrithesh works on Windows and has no Mac. Mac changes are reviewed from the code and the macOS CI job (`macos-15`), plus a friend's Mac when a real-device check is needed. Commands in this file are written for Windows.

## Contents
1. [Done](#1-done)
2. [Waiting on you](#2-waiting-on-you)
3. [What Claude does next](#3-what-claude-does-next)
4. [Things to double-check](#4-things-to-double-check)
5. [Later (Phase 5)](#5-later-phase-5)

---

## 1. Done

### Pull requests

| PR | Branch | What | Merging it… |
| --- | --- | --- | --- |
| [#10](https://github.com/im-Amrith/Pulse/pull/10) | `claude/confident-cerf-8pbu4d` | Phase 1: open-source polish | changes the repo only |
| [#11](https://github.com/im-Amrith/Pulse/pull/11) | `claude/website-star-button` | Phase 2 + blog posts: website | **deploys pulse-bot.dev** once the Cloudflare secrets are set |
| [#12](https://github.com/im-Amrith/Pulse/pull/12) | `claude/launch-kit` | Phase 3: launch kit (this folder) | changes the repo only |

**Since Checkpoint 3 (6 Nov):**

| PR / issue | State |
| --- | --- |
| [#10](https://github.com/im-Amrith/Pulse/pull/10) open-source polish | **merged**; `windows.yml` run by hand on 6 Nov: success |
| [#13](https://github.com/im-Amrith/Pulse/pull/13) by @Saikat556: "Notifications" label on macOS (closes #1) | **merged**, the first outside contribution |
| [#16](https://github.com/im-Amrith/Pulse/pull/16) CI: `macos-14` → `macos-15` (GitHub retired macos-14 on 2 Nov) | **merged** |
| [#20](https://github.com/im-Amrith/Pulse/pull/20) Electron 38 → 42 | **merged**. Replaces Dependabot's #14 (closed). Dependabot alerts: 33 → **0**. CI now also starts the real app on Windows and macOS. Not in a release yet. |
| 60 fps promo | **live** on pulse-bot.dev (new file names `…-60fps.mp4`, so caches can't serve the old 30 fps copies); `promo/final/` holds the 60 fps renders |
| [#15](https://github.com/im-Amrith/Pulse/pull/15) by @laozhej: tests for `store.js` (closes #3) | open, reviewed: test files only. Needs a fresh CI run (see 2A) |
| [#19](https://github.com/im-Amrith/Pulse/pull/19) by @laozhej: keyboard-accessible Plan checkboxes (closes #5) | open, reviewed: real buttons, focus kept after toggling. Needs CI |
| [#18](https://github.com/im-Amrith/Pulse/pull/18) by @laozhej: Settings toggle to hide CPU/RAM (closes #2) | open, reviewed. Needs CI |
| Blog post 3 (Mac RAM) | now uses a real reading: a friend's Mac showed **99% on 0.2.1 and 51% on 0.2.2**. The 99% → 46% table is labelled as the test's sample. |
| Blog post dates | all **10 December 2026**, launch day |
| Notifications guide | live at https://pulse-bot.dev/blog/claude-code-notifications/ (targets "Claude Code notifications" searches); dev.to copy in `devto/` |
| SEO | structured data, keyword title, pages.dev copy set to noindex. Search Console and Bing are yours to set up (H below). |
| `loadToken()` keeps old file permissions when it replaces a bad `hook-token` | found while reviewing #15; offered to @laozhej in the #15 reply (see section 3) |

### Phase 1: open-source polish ([#10](https://github.com/im-Amrith/Pulse/pull/10))
- **README:**
  - 9-second demo loop at the top (`.github/media/pulse-demo.gif`, 4.3 MB, cut from the 16:9 promo); the poster shows for reduced-motion users
  - badges: release, licence, CI, platforms, stars
  - ⭐ call to action
  - FAQ: Is it safe? What does Connect change? Why Electron? Why unsigned? Linux? Is it official?
  - a note that release builds are made on GitHub Actions
- **CHANGELOG.md:** 0.1.0 → 0.2.2, from the git history and the Pulse-releases notes.
- **CODE_OF_CONDUCT.md:** Contributor Covenant 2.1. Reports go through GitHub private reporting or an issue. No email address.
- **`.github/pull_request_template.md`**, matching CONTRIBUTING.md.
- **`.github/workflows/windows.yml`:** on `v*` tags (or by hand) it runs:
  - the tests
  - a check that the tag matches `package.json`
  - `npm run release` on `windows-latest`
  - a smoke test of the built `Pulse.exe`

  Then it uploads `Pulse-win-x64.zip` and its `.sha256` as an artifact. **It never publishes a release.**
- **`.github/media/social-preview.png`** (1280×640, gold on black).
- **CONTRIBUTING.md and SECURITY.md:** improved (Node 22, starter issues, how releases work, what's out of scope).
- **Starter issues** (already open on GitHub):
  - [#1](https://github.com/im-Amrith/Pulse/issues/1) Settings says "Windows notifications" on macOS (a real bug found in the code)
  - [#2](https://github.com/im-Amrith/Pulse/issues/2) Settings toggle to hide CPU and RAM
  - [#3](https://github.com/im-Amrith/Pulse/issues/3) Tests for `store.js`
  - [#4](https://github.com/im-Amrith/Pulse/issues/4) More colour themes
  - [#5](https://github.com/im-Amrith/Pulse/issues/5) Plan checkboxes can't be used with the keyboard
  - [#6](https://github.com/im-Amrith/Pulse/issues/6) Keyboard navigation in the panel
  - [#7](https://github.com/im-Amrith/Pulse/issues/7) Accessibility pass
  - [#8](https://github.com/im-Amrith/Pulse/issues/8) Localisation groundwork
  - [#9](https://github.com/im-Amrith/Pulse/issues/9) Investigate Linux support

### Phase 2: website ([#11](https://github.com/im-Amrith/Pulse/pull/11))
- **Star on GitHub** ghost button in the nav, under the download buttons, and in the footer.
  - One request to the GitHub API, cached for an hour.
  - If the request fails, the count hides and the button still works.
  - On phones the nav version shows the mark and the count only.
  - The `aria-label` includes the count. No third-party iframe.
- **Open source:** a "Free and open source · MIT" line above the hero, and a "Built in the open" block (code, CONTRIBUTING, good first issues).
- **SEO:**
  - the title and description now cover Windows and macOS
  - Open Graph and Twitter tags, `website/assets/og.jpg` (1200×630)
  - canonical URL, `robots.txt`, `sitemap.xml`
  - the old "0.1.0" text is replaced from `version.json`
- **Blog at `/blog/`:** plain HTML in the site's style.
  - `npm run blog` builds the index, the RSS feed (`feed.xml`) and the sitemap; every deploy runs it.
  - New posts start from `website/blog/_template.html`.
- **`.github/workflows/site.yml`:** deploys `website/` to Cloudflare Pages on pushes to `main`, and skips the deploy until the secrets exist. `node scripts/deploy.js --build` builds without deploying.
- **Checked locally** at 1440 px and 375 px:
  - no horizontal scroll and no console errors
  - star count shown when the API answers; hidden, with working buttons, when it's blocked
- The sphere bot, background videos, promo film and motion are unchanged.

### Phase 3: content
- **Blog posts** (on [#11](https://github.com/im-Amrith/Pulse/pull/11)):
  - [Cutting an Electron app's memory from 530 MB to 315 MB with a 12 KB native helper](https://pulse-bot.dev/blog/electron-memory-530-to-315/)
  - [How Pulse sits between Claude Code and your Allow button](https://pulse-bot.dev/blog/claude-code-hooks-allow-button/)
  - [Why your Mac says 99% RAM (and how Activity Monitor really counts it)](https://pulse-bot.dev/blog/mac-99-percent-ram/)

  (The links work once #11 is merged and deployed.)
- **Launch kit** (on [#12](https://github.com/im-Amrith/Pulse/pull/12), this folder):
  - [posts.md](posts.md): Show HN, Reddit ×4, X thread, Product Hunt (for later), Discord, awesome-claude-code notes
  - [shorts.md](shorts.md): 15 hooks with captions, hashtags and footage; YouTube titles and descriptions with chapters; 5 follow-up short ideas
  - [plan.md](plan.md): two-week calendar in IST and US time, spacing rules, replies to common questions, measuring, later steps with costs
  - [devto/](devto/): the three posts for dev.to and Hashnode, with `canonical_url` set to pulse-bot.dev

---

## 2. Waiting on you

Do these in order. Tell Claude "done" (or paste the error) after each group.

### Already done
- Labels `idea`, `mac` and `windows` created and applied.
- Discussions set up (welcome post, categories), social preview uploaded, repo pinned, Dependabot alerts and security updates on.
- Cloudflare: API token, both GitHub secrets, Web Analytics, and a `www` → `pulse-bot.dev` redirect.
- GitHub Sponsors profile live at https://github.com/sponsors/im-Amrith.
- #10 merged and the Windows workflow tested.

### A. Merge the contributor PRs (in this order)
1. **#15, #19, #18.** Each one first needs a CI run on the current workflows: their old runs were queued before #16, so they show a cancelled `test (macos-14)`. On each PR, click **Update branch** (near the bottom of the Conversation tab). That starts a new run with `test (macos-15)`; if GitHub asks, click **Approve and run workflows**. Merge when `test (windows-latest)`, `test (macos-15)` and `test (ubuntu-latest)` are green.
2. After each merge, post the drafted reply. The drafts are in the chat with Claude; the #15 reply offers @laozhej the `loadToken()` fix.
3. #19 fixes #5, so #5 doesn't need assigning.

### B. Protect `main`
1. At https://github.com/im-Amrith/Pulse/settings/rules, choose **New ruleset → New branch ruleset**. Name it `main`, set **Enforcement status** to **Active**.
2. **Bypass list → Add bypass → Repository admin → Always allow**, so your own direct pushes still work.
3. **Target branches → Add target → Include default branch.**
4. Tick **Restrict deletions**, **Block force pushes** and **Require status checks to pass**, and add `test (windows-latest)`, `test (macos-15)` and `test (ubuntu-latest)`. Leave "Require branches to be up to date" off.
5. **Create.**

### C. Sponsors button on the repo
Tell Claude to add `.github/FUNDING.yml` (`github: im-Amrith`), so the **Sponsor** button shows on the repo too.

### D. Merge #12 and #11
1. **#12 (this launch kit):** after your rewrites in E. Merging only changes the repo.
2. **#11 (website):** merged; the site deploys automatically through `site.yml` on every change to `main`.

### E. Edit the drafts before anything is posted
1. **Subreddit rules:** Reddit was blocked from Claude's session, so no rules are quoted. For each subreddit, open its rules page and fill in the box under its draft in [posts.md](posts.md) (self-promo allowed, which days, flair, title format).
2. **Show HN rules:** HN was blocked too. Read https://news.ycombinator.com/showhn.html and https://news.ycombinator.com/newsguidelines.html.
3. **Rewrite the posts in your own words.** Communities notice copy-paste, and awesome-claude-code requires recommendations to be written by a person.
4. **Post 3 credit:** it says "a friend's Mac". Add their name or handle if they'd like the credit.
5. **Check the claim in post 1** that you measured before/after totals rather than each change separately. Change it if you measured more.
6. **Start date:** Day 1 is Thursday 10 December 2026. If it moves again, tell Claude: the calendar and the blog dates move together.

### F. Posting (Phase 4, with Claude)
Post each piece yourself, from your own accounts, in the order in [plan.md](plan.md). Paste each link back to Claude.

| Day | Date | Channel | Account |
| --- | --- | --- | --- |
| 1 | Thu 10 Dec | Show HN (19:00 IST), then the X thread, then Discord | Hacker News, X, Discord |
| 2 | Fri 11 Dec | r/ClaudeAI; awesome-claude-code issue form | Reddit, GitHub |
| 3, 8, 10, 13 | Sat 12, Thu 17, Sat 19, Tue 22 Dec | Shorts / Reels / TikTok | YouTube, Instagram, TikTok |
| 5 | Mon 14 Dec | dev.to / Hashnode (hooks post); r/ClaudeCode | dev.to / Hashnode, Reddit |
| 6 | Tue 15 Dec | YouTube 16:9 promo | YouTube |
| 7 | Wed 16 Dec | dev.to / Hashnode (memory post); r/SideProject | dev.to / Hashnode, Reddit |
| 8 | Thu 17 Dec | r/Windows11 | Reddit |
| 9 | Fri 18 Dec | dev.to / Hashnode (Mac RAM post) | dev.to / Hashnode |
| 12 | Mon 21 Dec | dev.to / Hashnode (notifications guide) | dev.to / Hashnode |
| 14 | Wed 23 Dec | Recap post and a "Two weeks of Pulse" Discussion | X, GitHub |

Never ask for upvotes or stars, and space the subreddits at least a day apart.

### G. Measure (daily, during the two weeks)
Run the `gh api` commands in [plan.md](plan.md#measuring) once a day and note the numbers; GitHub keeps traffic for 14 days only. Check Cloudflare Web Analytics for visits and referrers.


### H. Search engines (before you post on Day 1)
1. **Google Search Console:** https://search.google.com/search-console → **Add property → Domain** → `pulse-bot.dev` → accept **Verify with Cloudflare**. Then **Sitemaps** → submit `https://pulse-bot.dev/sitemap.xml`, and **URL inspection** → `https://pulse-bot.dev/` → **Request indexing** (repeat for the notifications guide).
2. **Bing Webmaster Tools:** https://www.bing.com/webmasters → **Import from Google Search Console**.
3. **Cloudflare → Caching → Configuration → Crawler Hints: On.**
---

## 3. What Claude does next

| When | What |
| --- | --- |
| When you say so (C) | Add `.github/FUNDING.yml` (`github: im-Amrith`) on a branch and open a PR |
| `loadToken()` permissions | Done in the Rust rewrite: `store.rs` creates the token file with mode 0600 on macOS and Linux. |
| Next release (0.3.0) | Now the Tauri rewrite. Build both apps from the Windows and Mac build workflows on `main`, publish them on Pulse-releases (your step), then merge `claude/tauri-site-posts` so the site and blog match. |
| After you've edited the drafts | Fold your edits into `launch/` and the blog posts, re-check limits (titles, tweets), and push |
| Before #11 is merged | Re-check the blog after your edits, and confirm with you that the secrets are set |
| After #11 is merged | Check https://pulse-bot.dev shows the star button, the blog and the three posts, that the OG image appears, and that the Actions run deployed (or skipped cleanly) |
| Phase 4, each posting day | Walk you through the next channel in the plan; after you paste the link, draft replies to the first comments when you ask |
| If the start date changes | Shift every date in [plan.md](plan.md) |
| Bugs reported during the launch | Open issues with details. App behaviour isn't changed without your OK. |

Claude won't post, merge to `main`, deploy, create releases or change settings without your explicit OK for that specific action.

---

## 4. Things to double-check

- **Site palette.** The live site uses its ink-blue palette, so the star button follows it. The OG image and the social preview are gold on black. Say if you want the OG image in blue to match the site.
- **Star count.** It was tested with a mocked API response and with the API blocked. The real count shows once the site is live.
- **CDN check.** Claude's session couldn't reach jsDelivr or Google Fonts. The local test used the same pinned versions of three, GSAP and Lenis from npm, and local fonts. After deploying, open the live site once on desktop and phone.
- **Release builds wording.** The README says release zips are built on GitHub Actions, and that the 0.2.2 Windows zip was built on your PC. From the next release on, publish the zip from the workflow artifact, so that statement stays true.
- **awesome-claude-code eligibility:** the repo must be 14 days old (it has been since 18 November 2026) or have 100+ stars. Pulse is eligible now.
- **Blog post dates** are all 10 December 2026, launch day. To change them, edit `pulse:date` and the visible date in each post, then run `npm run blog`.
- **Changing site media:** assets are cached for 30 days as immutable. A replaced video or image needs a new file name, or visitors keep the old one.

---

## 5. Later (Phase 5)

Written up with costs in [plan.md → Later](plan.md#later-not-now). Not started.
1. **Code signing:** Azure Trusted Signing (~$10/month) for Windows, and the Apple Developer Program ($99/year) for notarization. About $220/year for both. Both build scripts already support signing once the secrets exist.
2. **After signing:** post to r/macapps and launch on Product Hunt (drafts in [posts.md](posts.md)).
3. **Linux build investigation** ([#9](https://github.com/im-Amrith/Pulse/issues/9)).
4. **Sponsors:** profile live. Tiers: see the chat (no features locked behind sponsorship).
5. **A possible "Pulse Pro"** (~$5–9 one-time) for extras only. The core stays free and MIT. Decide after the launch numbers are in.
