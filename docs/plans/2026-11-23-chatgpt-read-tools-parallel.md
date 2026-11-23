---
title: Read tools without asking, Sign in with ChatGPT (SIWC), parallel reviews in the bell
phase: done
session: 2d49f0d0-d673-4eb9-a410-1a1a84cf2751
ticket:
updated: 2026-11-23
---

## Goal
Agents can read and search files without a prompt when the reviewer allows it. The reviewer signs in
with ChatGPT so Codex reviews use their ChatGPT plan, and picks the model and effort in the Reviews
tab. Several reviews run at once and the title bar bell shows how far they are.

## Approach
- **Read tools.** Permission prompts now carry the ACP tool kind (from the request, else from the
  earlier tool call with the same id). A new switch, off by default, answers prompts whose kind is
  read or search. Fetch reaches the network and gets its own kind, so it still asks; so does any
  prompt carrying a shell command, which keeps going through the read-only command classifier.
  Trusting an agent's "read" label on a shell command would let it label `rm` as a read.
- **Codex over the current ACP adapter.** `@zed-industries/codex-acp` is archived and fails with
  ChatGPT sign-in ("The 'gpt-6.1-sol' model is not supported when using Codex with a ChatGPT
  account", in a local run log). The built-in Codex moves to `@agentclientprotocol/codex-acp`,
  and saved settings still on the old package are migrated. A probe of 2.9.0 shows `model` and
  `reasoning_effort` options with the same values as the app-server's `model/list`, plus a
  `fast-mode` option the client took for the mode setting; the asking mode is now looked up
  among every mode-like setting.
- **Sign in with ChatGPT** follows OpenAI's ChatGPT plan usage flow for open-source apps
  (developers.openai.com/siwc/token-sharing-open-source). The user picked it over Codex app-server
  login, which the app-server docs allow for local apps but recommend migrating from. Switchfold
  registers with `client_id=dynamic_agent_client`, a stable `urn:uuid:` host id and
  `agent_name_hint=Switchfold`. It uses PKCE over a loopback callback on 127.0.0.1 (1455, else any
  free port). The ID token is checked against OpenAI's JWKS (RS256), plus issuer, audience, expiry
  and nonce. Records live in the Keychain. Tokens renew with 15 minutes left, and sign-out revokes
  the refresh token. A later sign-in reuses the issued client id. The Codex CLI's own sign-in is
  never read or changed.
- **Reviews stay on ACP.** For a Codex agent with ChatGPT signed in, the run gets `ACCESS_TOKEN`
  and a `CODEX_HOME` (`~/.switchfold/codex-chatgpt`) whose config.toml defines the
  `openai_chatgpt_plan` provider, as OpenAI's Codex app-server guide sets it. A spike against a
  local listener showed codex-acp 2.9.0 then sends `POST /v1/responses` with
  `Authorization: Bearer <token>`, the picked model and effort, `store:false` and `stream:true`.
- **Model and effort** come from `GET /v1/models` (`visibility: list`, `supported_reasoning_levels`).
  The SIWC UI guidelines set the wording: "Continue with ChatGPT", "Using ChatGPT plan" next to the
  pickers, "Manage usage" linking to chatgpt.com/settings/usage, a one-time "You’re using your
  ChatGPT plan" welcome, and Manage usage as the main action when a review hits the plan limit.
- **Parallel reviews.** Runs already live in one global per pull request; a test proves two pull
  requests and two agents run at once. The one-run-per-agent-per-PR rule stays. The bell shows
  the running count and their mean progress, passed to `chrome_ui` as plain numbers; the
  workspace observes each run so the bell repaints as runs move. Clicking it lists the runs first.

## Tasks
### 1. Read tools without asking
Files: crates/acp_client/src/session.rs, crates/acp_client/src/options.rs, crates/agent_review_ui/src/permission.rs, crates/agent_review_ui/src/run_card.rs, crates/settings_model/src/lib.rs, crates/settings_agents_ui/src/lib.rs, crates/workspace_ui/tests/ui.rs
Accept: `cargo test -p acp_client` and `cargo test -p agent_review_ui`; UI gate: a test toggles the switch and a read-kind prompt is answered while a fetch and a command still ask; quoted failure; scene 07c-agents.
Verified: `cargo test -p acp_client` → 12 + 5 passed (the mock agent's request carries no kind and the prompt reads Execute from its tool call; Codex-shaped modes pick `mode=read-only` past `fast-mode`). UI: `agents_read_and_search_files_unasked_once_the_setting_allows_it` passes and fails with "a read tool runs without asking" when `permission::screen` drops the read-tool check. Scene target/screenshots/07c-agents-dark.png shows the switch. `cargo test -p workspace_ui` passes.
### 2. Codex on the current ACP adapter
Files: crates/settings_model/src/lib.rs, crates/workspace_ui/src/launch.rs
Accept: `cargo test -p settings_model` with a migration test.
Verified: `cargo test -p settings_model` → 11 passed, including `the_archived_codex_adapter_moves_to_the_current_one` (a pinned custom command is left alone). Scene 07c-agents shows Codex launched with @agentclientprotocol/codex-acp@latest.
### 3. Sign in with ChatGPT
Files: crates/openai_account/*, crates/app_state_ui/src/chatgpt_store.rs, crates/settings_accounts_ui/src/lib.rs, crates/agent_review_ui/src/{start_form,chatgpt,question,run_card}.rs, crates/workspace_ui/src/{launch,workspace}.rs, crates/screenshots_ui/src/main.rs
Accept: `cargo test -p openai_account` against a stand-in OpenAI server; UI gate for sign-in, sign-out, the welcome, the Reviews-tab pickers, the token reaching Codex, and Manage usage on a plan limit; quoted failures; scenes. The live browser sign-in is done by the user.
Verified: `cargo test -p openai_account` → 6 unit + 3 integration tests (register, renew, revoke, sign in again with the issued client id; a forged ID token refused; a callback with the wrong state refused). UI: `settings_continue_with_chatgpt_and_sign_out_again` fails with "signing out offers Continue with ChatGPT again" when the alert's OK does nothing. `codex_offers_model_and_effort_once_signed_in_with_chatgpt` fails with "Codex offers ChatGPT before offering models" when the prompt is skipped, with "the first sign-in opens the ChatGPT plan welcome" when the welcome is dropped, and with "Codex gets the ChatGPT plan's token" when the env isn't passed. `a_review_stopped_by_the_plan_limit_offers_manage_usage` fails with "a plan limit sends the reviewer to ChatGPT's usage settings" without the button. Scenes target/screenshots/07-accounts-dark.png, 07h-accounts-chatgpt-dark.png, 05d-start-codex-chatgpt-dark.png, 05e-start-codex-signed-out-dark.png. Live: one approved Codex turn through @agentclientprotocol/codex-acp@2.9.0 on gpt-6-luna/low → "ok", Completed (Codex CLI login, not SIWC). Live, by the user on 2026-11-23: Continue with ChatGPT completed in the browser (credentials, registration and host id present in the Keychain), then a Codex review on ooms-release-toggles#342 ran through @agentclientprotocol/codex-acp 2.10.0 with CODEX_HOME=~/.switchfold/codex-chatgpt and streamed its answer (run log ooms-release-toggles-342-codex-1795429844.log).

### 4. Parallel reviews and progress in the bell
Files: crates/chrome_ui/src/title_bar.rs, crates/workspace_ui/src/workspace.rs, crates/agent_review_ui/src/lib.rs
Accept: UI gate: reviews on two pull requests run at once, the bell's count and progress bar change as a run moves, and clicking it lists both runs; quoted failure; scene.
Verified: `reviews_of_two_pull_requests_run_at_once_with_their_progress_in_the_bell` passes: two PRs review at once, the count reads 2 then 1, the bar grows when a run on the other PR moves, and Enter in the bell's list opens the newest run on the Reviews tab. Removing the workspace's run observation fails it with "a review moving on another pull request asks the title bar to repaint". Scene target/screenshots/05b-reviews-tab-light.png shows the count on the bell. Scene target/screenshots/05f-bell-reviews-light.png shows the open list (newest run first) and the count and partly filled bar on the bell.
### 5. Full checks
Accept: `cargo test --workspace`, clippy on changed crates, `jj diff --stat` reviewed.
Verified: `cargo test --workspace` → 325 passed, 0 failed. `cargo clippy --all-targets` on the changed crates → no new warnings (only the manifest's existing unused app_ui/screenshots_ui entries). rustfmt on changed files only.
## Log
- 2026-11-23: switched sign-in from Codex app-server login to SIWC at the user's choice; the app-server code was replaced.
- 2026-11-23: the read-tools switch would have answered none of the prompts in the local run logs (all commands, one fetch, one write, Switchfold's own tool); it covers agents that ask before Read/Search tools. Run logs now record each prompt's kind.
- 2026-11-23: a bare curl to the authorize endpoint answered 400 invalid_authorize_request; the same flow from the app in a browser signed in fine, so the probe wasn't representative.
- 2026-11-23: the three unused app-server files were deleted with the user's OK.
- 2026-11-23: Codex didn't show in the Reviews tab at first because it was switched off in the user's settings, not because of this change.
- 2026-11-23: only one ChatGPT account at a time; the docs' multi-account picker is left for later.
- 2026-11-23: started from origin/main 57adfa94 in workspace switchfold-review.feat-chatgpt-agents-parallel-reviews.
- 2026-11-23: live probe of @agentclientprotocol/codex-acp@2.9.0 approved by the user; options listed above.
- 2026-11-23: a test frame paints whether or not anything asked for one, so the bell test also counts workspace notifications to catch a stale bell.
- 2026-11-23: a run whose prompt carries the diff counts every file as seen, so it reads 100% until it shares a plan; the bell inherits that.
