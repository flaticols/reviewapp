---
title: Refresh and Back in the pull request title bar
phase: done
session: 1bd3df02-fc06-4b63-ad53-b264727c916f
ticket:
updated: 2026-11-26
---

## Goal
A pull request view gets a Refresh button that fetches it again from GitHub, and its Back
button moves from the left sidebar to the title bar, right after the traffic lights.

## Approach
- Back is an icon button, first in the title bar, before the sidebar toggle. Its tooltip names
  the list it returns to, which the sidebar button used to show as a label. It returns to the
  list directly, as the sidebar button did, so it works with the sidebar hidden and in focus
  mode. The sidebar button and the `back_label` it needed are removed.
- Refresh sits with the review's actions, beside focus mode, and Cmd-R does the same in a
  review. It spins while the fetch runs and a failed fetch shows a notification. Rejected:
  reusing the silent `reload_detail` as is, since a refresh someone asked for that fails
  without a word looks like nothing changed.

## Tasks
### 1. Back in the title bar
Files: crates/chrome_ui/src/title_bar.rs, crates/workspace_ui/src/workspace.rs,
crates/review_thread_ui/src/{lib.rs,outline.rs,panes/view.rs}, crates/workspace_ui/tests/{ui.rs,panes.rs}.
Accept: `cargo test -p workspace_ui --test ui back_sits` passes, and fails with its own message when the button is not rendered.
Verified: `back_sits_after_the_traffic_lights_and_returns_to_the_list` → ok; with the button's render filtered out it failed with "a review shows Back with its left sidebar hidden".

### 2. Refresh in a pull request
Files: crates/app_state_ui/src/pull_request_store.rs, crates/review_thread_ui/src/{lib.rs,review_actions.rs,title.rs},
crates/github_api/src/source.rs, crates/workspace_ui/tests/sync.rs.
Accept: `cargo test -p workspace_ui --test sync refresh_in` passes, and fails with its own message when the button does nothing.
Verified: `refresh_in_a_pull_request_shows_what_changed_on_github` → ok; with refresh returning early it failed with "Refresh shows the title GitHub has now".

### 3. Done gate
Accept: `cargo test -p workspace_ui` passes; `cargo clippy` on the touched crates is clean; the `02-thread` screenshot shows both buttons.
Verified: `cargo test -p workspace_ui -p review_thread_ui -p chrome_ui -p app_state_ui -p github_api` → all ok (ui 64, panes 22, sync 4); clippy on the same crates with `--tests` → no warnings; `target/screenshots/02-thread-light.png` shows Back first in the title bar and Refresh before focus mode.

## Log
- 2026-11-26: plan written.
- 2026-11-26: `cargo fmt --all` reformats files this change doesn't touch, so it was not applied; the tree is not rustfmt-clean on main.
- 2026-11-26: a failed refresh shows a notification, but no test covers it: `FixtureSource` can't fail a detail fetch.
