---
title: ChatGPT assist - triage, data prep for Jev, merged findings, summaries, review suggestions
phase: done
session: 2d49f0d0-d673-4eb9-a410-1a1a84cf2751
ticket:
updated: 2026-11-23
---

## Goal
Besides Codex reviews over ACP, which stay as they are, the reviewer's ChatGPT plan can rate
findings, threads and pull requests, prepare text before it goes to TypeSafe's Jev, merge duplicate
findings from parallel agents, summarize pushes, failing checks and inbox pull requests, and suggest
review settings. Settings › ChatGPT turns each on and caps daily use.

## Approach
- **One Responses client** in `openai_account`: `POST /v1/responses` with the SIWC token,
  `store:false`, `stream:true`, read as server-sent events through `response.completed`, as
  OpenAI's ChatGPT plan usage docs require. Answers are JSON: the prompt asks for a JSON object
  and the reply is parsed leniently, so nothing depends on `text.format` being accepted on this
  route. `subscription_sharing_usage_limit_exceeded` stops further calls for the day.
- **`chatgpt_assist`** (no UI) holds the prompts and parsers, a `TriageProvider` over ChatGPT,
  and `JevPrep`, a provider wrapper that redacts locally (secrets, tokens, emails, URLs, hosts,
  logins) and optionally has ChatGPT describe the change so Jev sees no code. Its cache key gets
  a suffix so prepared and raw answers don't mix.
- **`assist_ui`** holds an `AssistStore` like `TriageStore`: it watches pull requests and runs,
  queues work only for features that are on, caches by input fingerprint, and counts calls
  against the daily cap (kept in preferences so a restart doesn't reset it).
- **Where it shows:** a Summary section in the review's right sidebar (one-line summary and
  "since your last review"), the inbox row's tooltip, an Explain button in the check log sheet,
  "Also found by" on a merged finding (duplicates hidden, never deleted), and a Suggested line
  with Apply in the Review with an agent form.
- **Settings › ChatGPT**: model and effort (default the cheapest listed model, low effort), daily
  cap, one switch per feature, today's count, and "Using ChatGPT plan". Everything is off by
  default; triage switches the triage provider between TypeSafe and ChatGPT.

## Tasks
### 1. Responses client and budget
Files: crates/openai_account/src/{responses,lib}.rs, tests/siwc.rs
Accept: `cargo test -p openai_account` with a stand-in SSE server: text deltas, completed, failed, usage limit.
Verified: `cargo test -p openai_account` → 9 unit + 3 SIWC + 1 streaming integration test (deltas joined, Bearer token, store:false/stream:true, usage limit before and mid-stream, a {"detail"} body, a stream cut before response.completed). Live call 1 of 12: gpt-6-luna/low answered {"ok": true}.

### 2. chatgpt_assist: prompts, ChatGPT triage, JevPrep
Files: crates/chatgpt_assist/*
Accept: `cargo test -p chatgpt_assist`: parsing, redaction cases, JevPrep sends no code when describing.
Verified: `cargo test -p chatgpt_assist` → 9 passed (budget reserve and pause, rubric mapping, redaction, JevPrep shows no code when describing, merges only within nearby cross-agent groups, suggestion keeps offered values). Live calls 2–8 (`tests/live.rs`): triage rated a logged token critical/security, Jev would see only a description, the two findings merged, summary, digest, check explanation and a quick/low suggestion all answered.

### 3. Settings › ChatGPT
Files: crates/settings_model, crates/settings_ui, crates/settings_chatgpt_ui, crates/screenshots_ui
Accept: UI gate: switches persist, model/effort pickers fill from the account; scene.
Verified: the assist tests drive every switch on the page and assert it painted checked; the usage line reads "0 of 50 calls used today" before and a higher count after summaries run. Scene target/screenshots/07i-chatgpt-dark.png.

### 4. AssistStore and the five features in the UI
Files: crates/assist_ui, crates/triage_ui, crates/providers/typesafe_ui, crates/pr_list_ui, crates/review_thread_ui, crates/check_log_ui, crates/agent_review_ui, crates/review_model, crates/app_state_ui
Accept: UI gate per feature with the sample ChatGPT account; quoted failures; scenes.
Verified: crates/workspace_ui/tests/assist.rs → 11 passed, each turned on through its switch on Settings › ChatGPT. Broken on purpose, each failed on its own message: inbox summaries "each inbox row shows ChatGPT's summary"; sidebar "the sidebar says what the latest push changed"; check log "the log sheet shows why the check failed"; suggestion "Apply picks the depth"; merging "one finding absorbed the others"; ChatGPT triage "ChatGPT's rating shows on the row"; Jev description "TypeSafe sees ChatGPT's description, no title or paths". Scenes target/screenshots/01i-inbox-summaries-dark.png, 02v-review-summary-dark.png, 04b-check-explained-dark.png, 05g-suggested-review-dark.png. The redaction-only switch is covered by chatgpt_assist unit tests, not a UI test.

### 5. Full checks
Accept: `cargo test --workspace`, clippy on changed crates.
Verified: `cargo test --workspace` → 349 passed, 0 failed; `cargo clippy --all-targets` on the changed crates → no warnings; `cargo test -p workspace_ui` → 117 passed after restoring files rustfmt touched outside the change.

## Log
- 2026-11-23: advisor review found and fixed: triage restarted on every settings change and every token check (now only when the chosen provider changes; test `an_unrelated_setting_doesnt_restart_triage` fails with "a setting that doesn't change the provider neither restarts triage nor lifts its pause" without the fix); a merged duplicate could post with the review (now drafts and skipped everywhere; "a hidden duplicate never posts with the review"); Resume didn't re-ask paused work ("after Resume the paused summaries are asked again"); Explain waits for the log; Usage moved to the top of the page.
- 2026-11-23: more UI tests: `the_redaction_switch_puts_typesafe_behind_a_local_scrub` ("TypeSafe is asked again through the scrub, whose answers are kept apart"), `the_model_and_cap_pickers_change_what_chatgpt_uses` ("the next model is picked"), `the_plan_limit_pauses_chatgpt_until_resumed`. Scene 05h-merged-findings-dark.png.
- 2026-11-23: the live Codex review log showed every permission prompt was Switchfold's own MCP tool, titled `mcp.switchfold.*` by codex-acp 2.10; those are recognized now.
- 2026-11-23: the triage provider was picked by the assist store while that store was updating, which panicked; the budget moved to its own global.
- 2026-11-23: 8 of the 12 approved library calls used. In the app on the real account, the user tried Explain and Suggest and both worked; the saved budget shows 6 calls that day with 4 inbox summaries, because the user also turned on summaries and other features.
- 2026-11-23: the start form keeps the busy agent selected when reopened, so starting a second agent on the same pull request means picking another one (or Apply on a suggestion).
- 2026-11-23: stacked on feat/chatgpt-agents-parallel-reviews as feat/chatgpt-assist.
