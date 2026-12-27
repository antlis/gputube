# GPUTube

Lightweight, configurable YouTube desktop client: Rust + GPUI 0.2.2, mpv embedded via X11
(`--wid`) for playback, yt-dlp for data, YouTube's InnerTube API for account actions.
README.md is the short overview and docs/ holds the details (features, install, login, network, roadmap, research notes); CHANGELOG.md lists changes (update it with
every user-visible change).

## Build and run
- Building needs the nix-shell environment (linking fails without it):
  `source .nix-env && cargo build` (debug) or `cargo build --release`. `./run` starts the newest build.
  All builds use mpv. The optional native SABR source uses the sabr-probe helper built alongside the app by cargo build.
- Debug and release are separate binaries: rebuild the one the user runs.
- `cargo test` runs the unit tests (parsing, cast, platform helpers); there are none for the UI: verify
  UI changes by running the app (see below).

## Layout
The map of the code, how it fits together and where new code goes: [ARCHITECTURE.md](ARCHITECTURE.md). In short:
- `src/main.rs`: entry point only (command line, window). The rest is three layers; code uses the ones
  below it, never above (`platform` <- `backend` <- `app` / `ui`):
  - `src/app/`: the GPUI app. `mod.rs` holds the state (`GpuTube`) and `tick`; one file per feature
    (`playback`, `navigation`, `casting`, `browse`, `subscriptions`, `session`, `library`, `subtitles`,
    `input`, `menus`, `layout`, `commands`, ...), each an `impl GpuTube` block that starts with
    `use super::*;`. `app/view/` is the rendering (player, browser, settings, menus, overlays, info).
  - `src/ui/`: pieces that don't depend on the app's state: `theme.rs` (colours, `themed`), `tables.rs`
    (toggles and shortcut tables), `text_edit.rs`, `components.rs`, `icons.rs`, `textsel.rs`.
  - `src/backend/`: no GPUI. `yt.rs` yt-dlp listings, `account.rs` InnerTube, `player.rs` mpv IPC,
    `store.rs` settings/history/caches, `prefetch.rs` yt-dlp shim and helper, `cast.rs`, `cli.rs`,
    `proxy.rs`, `thumbs.rs`, `storyboard.rs`, `dearrow.rs`, `links.rs`, `http.rs`, `auth.rs`.
  - `src/platform/`: **all** OS-specific code (X11 embed, Wayland video / libmpv, MPRIS, sockets, process control, private
    files and locks, opening links). Don't put `libc`, `/proc`, Unix sockets or `xdg-*` anywhere else
    (the yt-dlp shim's file descriptors in `backend/prefetch.rs` are the one deliberate exception).
- Items shared between files are `pub(crate)`; a new feature goes in the matching `app/` file or a new one
  (add `mod name;` in `app/mod.rs`), its drawing in `app/view/`.
- Colors: always `themed(NAME)` (never `rgb(NAME)`); use `ON_ACCENT` for text on the accent color.
- New toggle: add the field to `Settings` (`backend/store.rs`, with default) and a row in a `*_TOGGLES`
  const (`ui/tables.rs`).
- Nothing may block the UI thread: yt-dlp, InnerTube and mpv queries run on background threads.

## Testing the UI
- Run against a private X display (Xvfb :99 + i3) with private XDG_CONFIG/DATA/CACHE dirs and
  `VK_ICD_FILENAMES` pointing at lavapipe; drive it with xdotool, capture with ImageMagick `import`.
- Test instances have no cookies: symlink the browser profile into the private config dir.
- Never kill the user's running instance (kill test processes by PID, not `pkill -f`).
- Don't change the user's real playlists or account while testing; undo anything you did.

## Releases
- Semantic versioning. To release: move the changelog's entries under a new `## X.Y.Z - date`
  heading, bump `version` in Cargo.toml (and let Cargo.lock follow), commit "Release X.Y.Z",
  then tag it: `git tag -a vX.Y.Z -m "gputube X.Y.Z"`. Push the tag only when asked.
- Maintainer's current Nix setup only: after releasing, update the personal Nix pin in
  `~/dotfiles` (`cd ~/dotfiles && nix flake update gputube --flake path:$PWD/nix`), verify the
  `gputube` lock node points at the release commit, then commit and push that dotfiles commit.
  This is specific to that personal Nix setup, not part of the GPUTube repo or a general release
  requirement.

## Issues
Use the software-factory format so an agent can pick up an issue without asking for missing details.
Bodies use `##` sections in this order (GitHub forms: `.github/ISSUE_TEMPLATE/bug.yml`, `feature.yml`):

- `## Problem` — what is wrong or missing, current behavior and scope. Bugs add
  `## Reproduction`, `## Expected behavior` and `## Actual behavior`.
- `## Acceptance criteria` — observable results that make the issue done.
- `## Affected surface` — UI/backend areas, files, settings, docs or packaging touched.
- `## Constraints` — safety and scope limits (fixture-only tests, no real account data, no UI-thread blocking).
- `## Verification` — unit/UI tests, fixtures, manual checks or measurements expected.
- `## Notes` / `## References` — optional background, design detail, related issues and docs.

Keep titles imperative and specific. Describe the desired behavior directly; do not name or
compare against other apps or competitors. Write `Not specified — needs triage.` for unknown
fields instead of inventing requirements; an issue is ready for factory work only when every
required section is filled.

## Software factory
When the user says **launch software-factory** (or asks to run an issue through the factory),
execute the complete loop below; the full playbook is in
`~/Documents/vault/ai/playbooks/software-factory.md` (read it when available).

1. **Pick/triage:** prefer an open `factory:ready` issue on the GPUTube roadmap board/project;
   every required issue section must be filled. If none are ready, propose the next triaged
   tickets (roadmap/performance/reliability) or fill missing issue sections before implementing.
2. **Implement:** use a dedicated git worktree and branch off `master` named
   `factory/<issue>-<slug>`; never edit the user's active worktree or share one between agents.
   Follow the architecture, styling and testing rules in this file, update `CHANGELOG.md` and
   docs for user-visible changes, and run the targeted checks for the change.
3. **PR:** commit the work, push the branch, open a PR whose body includes `Closes #<issue>`,
   mark it ready for review (`gh pr ready <PR>`) so the OpenCode workflow runs, and set the
   issue's project status to **In review**.
4. **Review loop:** run `python3 scripts/factory_review.py <PR> --wait --json` and wait for a
   verdict for the current head SHA. Only exit `0` (clean) for the current head counts. On
   findings, fix every finding, rerun targeted checks, commit and push; the push starts a new
   review for the new head, then repeat. Cap at 3 fix/push cycles, then comment the remaining
   findings and stop for a human. Draft/unavailable/error/pending timeouts or an exhausted loop
   are blockers: comment them and stop.
5. **QA:** once review is clean for the current head and required CI is green, run
   `python3 scripts/factory_qa.py <PR>`. It posts/updates one sticky PR comment
   (`<!-- factory-qa -->`) with the head-bound gates, UI e2e screenshot/video links, linked
   issue acceptance criteria and blockers. Exit `0` passed, `1` failed, `2` pending, `3` error;
   re-running replaces the report for the current head, and stale screenshots from an older UI
   e2e run are ignored. A push invalidates the previous report. Set the issue to **Ready for QA**
   only on exit `0`; failed/pending QA goes back to the implementer or waits.
6. **Approval gate:** when presenting **Ready for QA**, show the issue's **Acceptance criteria**
   checklist verbatim, the QA verdict and any manual-only items, direct links to the current
   head's screenshots and videos, and explicitly say which screenshots/videos demonstrate the
   feature and each criterion are ready. Ask **"OK to merge?"** Never merge or move the issue to
   **Done** without explicit human approval; silence or a passing report is not approval.
7. **Merge:** on explicit approval, verify every acceptance criterion against the QA evidence,
   tests and screenshots; tick the verified criteria on the issue and in the sticky PR QA
   report comment; merge with a merge commit (`gh pr merge <PR> --merge`); move the issue to
   **Done** and pull `master`. Suggest the next tickets to work on (prefer `factory:ready`) so
   delivery continues as a non-stop loop.
8. **Release:** never release or tag automatically. Releases are a separate task the human
   commands after deciding enough features are ready.

## Automated review loop
The OpenCode review workflow posts a sticky PR comment (`No findings.` or `## High/Medium/Low`);
it is advisory and only runs on non-draft PRs. After pushing, wait for the verdict for the
current head SHA with:

```bash
python3 scripts/factory_review.py <PR> --wait --json
```

Exit codes: `0` clean, `1` findings (the review body is printed), `2` pending/timeout, `3`
draft/failed/unavailable/unknown. Treat only exit 0 for the current head as clean, and mark a
draft PR ready (`gh pr ready <PR>`) once local checks pass so review can run. On findings, fix
every finding, rerun the targeted checks, commit and push; the push triggers a new review. Cap
at 3 fix/push cycles, then stop for a human. Move the issue to **Ready for QA** only when the
review is clean for the current head and required CI is green; never merge automatically.

After review is clean, run `python3 scripts/factory_qa.py <PR>`. It updates one sticky PR comment
(`<!-- factory-qa -->`) with the head-bound review/check gates, UI e2e screenshot links, linked
issue acceptance criteria and blockers. Exit `0` passed, `1` failed, `2` pending, `3` error;
re-running replaces the comment for the current head (stale screenshots from an older UI e2e run
are ignored). Move the issue to **Ready for QA** only on exit `0`; failed/pending QA goes back to
the implementer or waits. Once QA passes and the issue is Ready for QA, stop and ask the human
`OK to merge?`, showing the issue's **Acceptance criteria** checklist verbatim alongside the QA
verdict and any manual-only items, so they can double-check before approving. Whenever presenting
**Ready for QA**, provide direct links to the current head's screenshots and videos (UI e2e
comment/run artifacts) and explicitly state which screenshots or videos demonstrate that the
feature and each acceptance criterion are ready (for example selected state, dark/light themes,
narrow layout). Do not rely only on a generic artifact or workflow link. Never merge or move the
issue to Done until the human explicitly confirms; silence or a passing report is not approval.

When the human approves merging, verify every **Acceptance criteria** point against the QA
evidence, tests and screenshots, tick the verified criteria on the issue **and in the sticky PR
QA report comment** (`<!-- factory-qa -->`) so both show checked boxes, merge the PR with a
merge commit (`gh pr merge <PR> --merge`), move the issue to **Done** and pull `master`. Do not
release or tag unless separately commanded: releases are a separate task once the human decides
enough features are ready. After the merge, suggest the next tickets to work on (prefer
`factory:ready`, then roadmap/triage) so ticket delivery stays non-stop.

## Conventions
- Minimal, surgical changes; match the surrounding style and comment density.
- Don't commit or push unless asked.
