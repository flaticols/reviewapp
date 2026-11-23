//! The ChatGPT features besides reviews, driven through Settings › ChatGPT with the
//! sample ChatGPT account, which answers every kind of request.

use std::sync::{Arc, Mutex};

use app_state_ui::StoresExt as _;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, px, size};
use pr_model::{PullRequestKey, RepoSlug};
use workspace_ui::{Workspace, launch};

fn featured() -> PullRequestKey {
    PullRequestKey::new(RepoSlug::new("flaticols", "switchfold"), 482)
}

fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Workspace>) {
    open_with(cx, false)
}

/// The sample workspace whose ChatGPT account answers with `answer`.
fn open_answering(
    cx: &mut TestAppContext,
    answer: impl Fn(&openai_account::ResponseRequest) -> Result<String, openai_account::RespondError>
    + Send
    + Sync
    + 'static,
) -> (AnyWindowHandle, Entity<Workspace>) {
    cx.update(|cx| {
        cx.set_global(Answers(Arc::new(answer)));
    });
    open_with(cx, false)
}

type Answer = Arc<
    dyn Fn(&openai_account::ResponseRequest) -> Result<String, openai_account::RespondError>
        + Send
        + Sync,
>;

struct Answers(Answer);

impl gpui_kit::Global for Answers {}

/// The sample workspace; with `failed_snapshot`, the featured pull request's snapshot
/// check has already failed instead of running for its first 25 seconds.
fn open_with(
    cx: &mut TestAppContext,
    failed_snapshot: bool,
) -> (AnyWindowHandle, Entity<Workspace>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        pr_list_ui::init(cx);
        review_thread_ui::init(cx);
        workspace_ui::init(cx);
        let home = std::path::PathBuf::from("/Users/test");
        let mut data = launch::sample_data(&home);
        if let Some(answers) = cx.try_global::<Answers>().map(|answers| answers.0.clone()) {
            data.chatgpt = Some(Arc::new(
                openai_account::ScriptedAccount::new(launch::sample_chatgpt_status())
                    .with_responder(move |request| answers(request)),
            ));
        }
        if failed_snapshot {
            let mut sample = fixtures::sample(pr_model::Timestamp::now(), &home);
            for detail in sample
                .details
                .iter_mut()
                .filter(|detail| detail.summary.key == featured())
            {
                for check in detail
                    .checks
                    .iter_mut()
                    .filter(|check| check.id == fixtures::SNAPSHOT_CHECK_ID)
                {
                    *check = fixtures::snapshot_check(pr_model::CheckStatus::Failed, 62);
                }
            }
            data.source = Arc::new(github_api::FixtureSource::new(
                sample.pull_requests,
                sample.details,
            ));
        }
        launch::install_stores(data, Some(home), cx);
        let mut look = settings_model::Preferences::default();
        look.appearance = settings_model::Appearance::Dark;
        theme_ui::apply(&look, None, cx);
    });
    let mut workspace = None;
    let handle = cx.open_window(size(px(1440.), px(900.)), |window, cx| {
        let view = cx.new(|cx| Workspace::new(window, cx));
        workspace = Some(view.clone());
        Root::new(view, window, cx)
    });
    cx.run_until_parked();
    (handle.into(), workspace.expect("workspace was built"))
}

fn settle(window: AnyWindowHandle, id: &'static str, cx: &mut TestAppContext) {
    let mut last = None;
    for _ in 0..40 {
        cx.run_until_parked();
        let bounds = cx
            .update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.try_find(id).map(|target| target.bounds())
            })
            .unwrap();
        if bounds.is_some() && bounds == last {
            return;
        }
        last = bounds;
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("{id} never came to rest");
}

fn label(
    window: AnyWindowHandle,
    id: impl Into<gpui_kit::ElementId>,
    cx: &mut TestAppContext,
) -> Option<String> {
    let id = id.into();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find(id)
            .and_then(|found| found.label().map(|label| label.to_string()))
    })
    .unwrap()
}

/// Signs the sample account in and dismisses the one-time welcome.
fn sign_in(window: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.stores()
            .chatgpt()
            .clone()
            .update(cx, |chatgpt, cx| chatgpt.sign_in(false, cx))
    });
    cx.run_until_parked();
    settle(window, "ok", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("ok", cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// Opens Settings, then its ChatGPT page through the navigation.
fn open_chatgpt_page(
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    cx: &mut TestAppContext,
) {
    cx.update_window(window, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_settings(settings_ui::SettingsPageKind::Accounts, window, cx)
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // Settings navigation rows are section-group-row; ChatGPT is the fourth.
        window.click("0-0-3", cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// Scrolls the ChatGPT page until `id` is on screen.
fn reveal(window: AnyWindowHandle, id: &'static str, cx: &mut TestAppContext) {
    for _ in 0..10 {
        let shown = cx
            .update_window(window, |_, window, cx| {
                window.render_frame(cx);
                let bottom = window.viewport_size().height - px(24.);
                window.try_find(id).is_some_and(|found| {
                    found.visible() && found.bounds().origin.y + found.bounds().size.height < bottom
                })
            })
            .unwrap();
        if shown {
            return;
        }
        cx.update_window(window, |_, window, cx| {
            window.scroll(
                "chatgpt-page",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-200.))),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
    }
    panic!("{id} never came on screen");
}

/// Turns on each switch on Settings › ChatGPT, then goes back to the list.
fn turn_on(
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    switches: &[&'static str],
    cx: &mut TestAppContext,
) {
    open_chatgpt_page(window, workspace, cx);
    for switch in switches {
        reveal(window, switch, cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(*switch).checked(),
                Some(false),
                "{switch} starts off"
            );
            window.click(*switch, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(*switch).checked(),
                Some(true),
                "{switch} turns on"
            );
        })
        .unwrap();
    }
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("back-to-pull-requests", cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn open_pull_request(
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    cx: &mut TestAppContext,
) {
    cx.update_window(window, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_pull_request(featured(), window, cx)
        });
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_chatgpt_page_turns_on_inbox_summaries_and_counts_the_calls(cx: &mut TestAppContext) {
    let (window, workspace) = open(cx);
    sign_in(window, cx);
    open_chatgpt_page(window, &workspace, cx);
    assert_eq!(
        label(window, "chatgpt-usage-today", cx).as_deref(),
        Some("0 of 50 calls used today"),
        "nothing is spent before a feature is on"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("back-to-pull-requests", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        label(window, "summary:flaticols/switchfold#482", cx),
        None,
        "no summaries while off"
    );
    turn_on(window, &workspace, &["inbox-summaries"], cx);
    assert_eq!(
        label(window, "summary:flaticols/switchfold#482", cx).as_deref(),
        Some("Summary: Render review thread as a single scroll with inline diffs."),
        "each inbox row shows ChatGPT's summary"
    );
    open_chatgpt_page(window, &workspace, cx);
    let used = label(window, "chatgpt-usage-today", cx).unwrap_or_default();
    let count: u32 = used
        .split(' ')
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    assert!(
        count > 0,
        "the summaries count against today's budget: {used}"
    );
}

#[gpui_kit::test]
fn the_review_sidebar_summarizes_the_pull_request_and_its_latest_push(cx: &mut TestAppContext) {
    let (window, workspace) = open(cx);
    sign_in(window, cx);
    turn_on(window, &workspace, &["push-digest", "inbox-summaries"], cx);
    open_pull_request(window, &workspace, cx);
    assert_eq!(
        label(window, "inspector-digest", cx).as_deref(),
        Some("The latest push reworks hunk anchoring; check the moved threads again."),
        "the sidebar says what the latest push changed"
    );
    assert_eq!(
        label(window, "inspector-summary", cx).as_deref(),
        Some("Summary: Render review thread as a single scroll with inline diffs."),
        "and what the pull request is about"
    );
}

#[gpui_kit::test]
fn a_failed_check_explains_itself_with_chatgpt(cx: &mut TestAppContext) {
    let (window, workspace) = open_with(cx, true);
    sign_in(window, cx);
    turn_on(window, &workspace, &["explain-checks"], cx);
    open_pull_request(window, &workspace, cx);
    let row = format!("inspector-check-{}", fixtures::SNAPSHOT_CHECK_ID);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(gpui_kit::SharedString::from(row), cx);
    })
    .unwrap();
    settle(window, "explain-check", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("check-explanation").is_none(),
            "nothing is asked until clicked"
        );
        window.click("explain-check", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        label(window, "check-explanation", cx).as_deref(),
        Some("A snapshot no longer matches the rendered thread."),
        "the log sheet shows why the check failed"
    );
}

#[gpui_kit::test]
fn review_with_an_agent_suggests_settings_and_applies_them(cx: &mut TestAppContext) {
    let sessions: Arc<Mutex<Vec<acp_client::ReviewRequest>>> = Arc::default();
    let seen = sessions.clone();
    cx.update(|cx| {
        cx.set_global(agent_review_ui::AgentLauncher::new(move |request, _| {
            seen.lock().unwrap().push(request);
            let (_, receiver) = async_channel::unbounded();
            (receiver, None)
        }))
    });
    let (window, workspace) = open(cx);
    sign_in(window, cx);
    turn_on(window, &workspace, &["suggest-review"], cx);
    open_pull_request(window, &workspace, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("cmd-shift-a", cx);
    })
    .unwrap();
    settle(window, "start-review", cx);
    assert_eq!(
        label(window, "start-form-suggestion", cx).as_deref(),
        Some("Suggested: Codex · GPT-6.2-Sol · Low · Quick"),
        "the form suggests an agent, model, effort and depth"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("start-form-apply-suggestion", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("depth-Quick").checked(),
            Some(true),
            "Apply picks the depth"
        );
        window.click("start-review", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let request = sessions
        .lock()
        .unwrap()
        .first()
        .cloned()
        .expect("the review started");
    assert!(
        request.command_line.contains("codex-acp"),
        "Apply picks Codex: {}",
        request.command_line
    );
    assert_eq!(
        (
            request.choices.model.as_deref(),
            request.choices.effort.as_deref()
        ),
        (Some("gpt-6.2-sol"), Some("low")),
        "and its model and effort"
    );
}

#[gpui_kit::test]
fn duplicate_findings_from_two_agents_merge_and_unmerge(cx: &mut TestAppContext) {
    use acp_client::{AgentEvent, ReportedFinding};
    let senders: Arc<Mutex<Vec<async_channel::Sender<AgentEvent>>>> = Arc::default();
    let kept = senders.clone();
    cx.update(|cx| {
        cx.set_global(agent_review_ui::AgentLauncher::new(move |_, _| {
            let (sender, receiver) = async_channel::unbounded();
            sender
                .try_send(AgentEvent::Connected {
                    name: None,
                    version: None,
                })
                .unwrap();
            kept.lock().unwrap().push(sender);
            (receiver, None)
        }))
    });
    let (window, workspace) = open(cx);
    sign_in(window, cx);
    turn_on(
        window,
        &workspace,
        &["merge-findings", "suggest-review"],
        cx,
    );
    open_pull_request(window, &workspace, cx);
    for round in 0..2 {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.press("cmd-shift-a", cx);
        })
        .unwrap();
        settle(window, "start-review", cx);
        if round == 0 {
            // Findings go straight into the pending review, so both duplicates arrive added.
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.click("drafts", cx);
            })
            .unwrap();
            cx.run_until_parked();
        }
        if senders.lock().unwrap().len() == 1 {
            // Claude Code is busy; the suggestion picks Codex to review alongside it.
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.click("start-form-apply-suggestion", cx);
            })
            .unwrap();
            cx.run_until_parked();
        }
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("start-review", cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
    assert_eq!(
        senders.lock().unwrap().len(),
        2,
        "two agents review at once"
    );
    for (ix, sender) in senders.lock().unwrap().iter().enumerate() {
        sender
            .try_send(AgentEvent::Finding(ReportedFinding {
                path: "crates/review/src/hunk.rs".into(),
                line: 31 + ix as u32,
                body: "apply_push mutates hunks while render iterates them.".into(),
            }))
            .unwrap();
    }
    cx.run_until_parked();
    let (primary, credited, hidden) = cx.update(|cx| {
        let store = cx.stores().pull_requests().read(cx);
        let detail = store.loaded_detail(&featured()).expect("loaded");
        let primary = detail
            .findings
            .iter()
            .find(|finding| !finding.also_found_by.is_empty())
            .expect("one finding absorbed the others");
        (
            primary.id.clone(),
            primary
                .also_found_by
                .iter()
                .map(|agent| agent.login.clone())
                .collect::<Vec<_>>(),
            detail
                .findings
                .iter()
                .filter(|f| f.merged_into.is_some())
                .count(),
        )
    });
    assert!(hidden >= 1, "duplicates are hidden, not deleted");
    let (posting_hidden, posting_kept) = cx.update(|cx| {
        let store = cx.stores().pull_requests().read(cx);
        let detail = store.loaded_detail(&featured()).expect("loaded");
        let added = |merged: bool| {
            detail
                .findings
                .iter()
                .filter(|f| f.state == review_model::FindingState::Added && f.is_merged() == merged)
                .count()
        };
        (added(true), added(false))
    });
    assert_eq!(
        posting_hidden, 0,
        "a hidden duplicate never posts with the review"
    );
    assert!(
        posting_kept >= 1,
        "the kept finding carries the reviewer's choice to post it"
    );
    assert!(
        credited.iter().any(|agent| agent == "Codex")
            || credited.iter().any(|agent| agent == "Claude Code"),
        "the other agent is credited: {credited:?}"
    );
    let tag = format!("also-found-{primary}");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(
            gpui_kit::ElementId::NamedInteger("timeline-filter".into(), 0),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    let mut shown = None;
    for _ in 0..8 {
        shown = label(window, gpui_kit::SharedString::from(tag.clone()), cx);
        if shown.is_some() {
            break;
        }
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.scroll(
                "timeline",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-2000.))),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
    }
    let shown = shown.expect("the merged finding's card is in the thread");
    assert!(
        shown.starts_with("Also found by "),
        "the card names the other agent: {shown}"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(
            gpui_kit::SharedString::from(format!("unmerge-{primary}")),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        label(window, gpui_kit::SharedString::from(tag), cx),
        None,
        "Unmerge shows each finding again"
    );
    let hidden = cx.update(|cx| {
        cx.stores()
            .pull_requests()
            .read(cx)
            .loaded_detail(&featured())
            .map(|detail| {
                detail
                    .findings
                    .iter()
                    .filter(|f| f.merged_into.is_some())
                    .count()
            })
    });
    assert_eq!(hidden, Some(0));
}

/// Answers triage with fixed ratings and records what it was shown.
struct Recorder(Mutex<Vec<triage::PullRequestInput>>);

impl triage::TriageProvider for Recorder {
    fn id(&self) -> &str {
        "typesafe"
    }
    fn model(&self) -> &str {
        "jev-latest"
    }
    fn triage_finding(
        &self,
        _: &triage::FindingInput,
    ) -> Result<triage::FindingTriage, triage::TriageError> {
        Err(triage::TriageError("not in this test".into()))
    }
    fn label_thread(
        &self,
        _: &triage::ThreadInput,
    ) -> Result<triage::ThreadLabel, triage::TriageError> {
        Err(triage::TriageError("not in this test".into()))
    }
    fn rate_pull_request(
        &self,
        input: &triage::PullRequestInput,
    ) -> Result<triage::PullRequestRisk, triage::TriageError> {
        self.0.lock().unwrap().push(input.clone());
        Ok(triage::PullRequestRisk::new(
            triage::ChangeKind::Fix,
            0.9,
            triage::Risk::Low,
            0.9,
        ))
    }
}

#[gpui_kit::test]
fn chatgpt_rates_the_inbox_when_triage_switches_to_it(cx: &mut TestAppContext) {
    let (window, workspace) = open(cx);
    sign_in(window, cx);
    assert_eq!(
        label(window, "kind:flaticols/switchfold#482", cx),
        None,
        "no triage without a provider"
    );
    turn_on(window, &workspace, &["chatgpt-triage"], cx);
    assert_eq!(
        label(window, "kind:flaticols/switchfold#482", cx).as_deref(),
        Some("Feature"),
        "ChatGPT's rating shows on the row"
    );
}

#[gpui_kit::test]
fn typesafe_sees_only_chatgpts_description_once_asked(cx: &mut TestAppContext) {
    let (window, workspace) = open(cx);
    sign_in(window, cx);
    let recorder = Arc::new(Recorder(Mutex::new(Vec::new())));
    let offered = recorder.clone();
    cx.update(|cx| {
        triage_ui::TriageStoreExt::triage(&*cx)
            .unwrap()
            .update(cx, |store, cx| {
                store.offer(
                    "typesafe",
                    Some(offered as Arc<dyn triage::TriageProvider>),
                    cx,
                )
            })
    });
    cx.run_until_parked();
    assert!(
        recorder
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|input| input.title.contains("Render review thread")),
        "TypeSafe sees the raw pull request before"
    );
    recorder.0.lock().unwrap().clear();
    turn_on(window, &workspace, &["describe-for-jev"], cx);
    let seen = recorder.0.lock().unwrap().clone();
    assert!(!seen.is_empty(), "TypeSafe is asked again");
    assert!(
        seen.iter().all(|input| input.title == "Pull request"
            && input.description == "A change to how review threads are drawn."
            && input.paths.iter().all(|path| path.starts_with("file"))),
        "TypeSafe sees ChatGPT's description, no title or paths: {seen:?}"
    );
    assert_eq!(
        label(window, "kind:flaticols/switchfold#482", cx).as_deref(),
        Some("Fix"),
        "TypeSafe's rating still shows"
    );
}

#[gpui_kit::test]
fn the_plan_limit_pauses_chatgpt_until_resumed(cx: &mut TestAppContext) {
    let limited = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let still = limited.clone();
    let (window, workspace) = open_answering(cx, move |request| {
        if still.load(std::sync::atomic::Ordering::SeqCst) {
            Err(openai_account::RespondError::UsageLimit(
                "Usage limit reached".into(),
            ))
        } else {
            launch::sample_chatgpt_answer(request)
        }
    });
    sign_in(window, cx);
    turn_on(window, &workspace, &["inbox-summaries"], cx);
    assert_eq!(
        label(window, "summary:flaticols/switchfold#482", cx).as_deref(),
        Some(""),
        "no summary while limited"
    );
    open_chatgpt_page(window, &workspace, cx);
    reveal(window, "chatgpt-resume", cx);
    limited.store(false, std::sync::atomic::Ordering::SeqCst);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("chatgpt-resume", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("chatgpt-resume").is_none(),
            "Resume clears the pause"
        );
        window.click("back-to-pull-requests", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        label(window, "summary:flaticols/switchfold#482", cx).as_deref(),
        Some("Summary: Render review thread as a single scroll with inline diffs."),
        "after Resume the paused summaries are asked again"
    );
}

/// Counts every pull request it is asked to rate, and fails each time.
struct Counter(std::sync::atomic::AtomicUsize);

impl triage::TriageProvider for Counter {
    fn id(&self) -> &str {
        "typesafe"
    }
    fn model(&self) -> &str {
        "jev-latest"
    }
    fn triage_finding(
        &self,
        _: &triage::FindingInput,
    ) -> Result<triage::FindingTriage, triage::TriageError> {
        Err(triage::TriageError("not in this test".into()))
    }
    fn label_thread(
        &self,
        _: &triage::ThreadInput,
    ) -> Result<triage::ThreadLabel, triage::TriageError> {
        Err(triage::TriageError("not in this test".into()))
    }
    fn rate_pull_request(
        &self,
        _: &triage::PullRequestInput,
    ) -> Result<triage::PullRequestRisk, triage::TriageError> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err(triage::TriageError("TypeSafe is down".into()))
    }
}

#[gpui_kit::test]
fn an_unrelated_setting_doesnt_restart_triage(cx: &mut TestAppContext) {
    let (window, workspace) = open(cx);
    sign_in(window, cx);
    let counter = Arc::new(Counter(std::sync::atomic::AtomicUsize::new(0)));
    let offered = counter.clone();
    cx.update(|cx| {
        triage_ui::TriageStoreExt::triage(&*cx)
            .unwrap()
            .update(cx, |store, cx| {
                store.offer(
                    "typesafe",
                    Some(offered as Arc<dyn triage::TriageProvider>),
                    cx,
                )
            })
    });
    cx.run_until_parked();
    let rated = counter.0.load(std::sync::atomic::Ordering::SeqCst);
    assert!(rated > 0, "TypeSafe is asked, fails, and triage pauses");
    open_chatgpt_page(window, &workspace, cx);
    reveal(window, "explain-checks", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("explain-checks", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        counter.0.load(std::sync::atomic::Ordering::SeqCst),
        rated,
        "a setting that doesn't change the provider neither restarts triage nor lifts its pause"
    );
}

#[gpui_kit::test]
fn the_model_and_cap_pickers_change_what_chatgpt_uses(cx: &mut TestAppContext) {
    let (window, workspace) = open(cx);
    sign_in(window, cx);
    open_chatgpt_page(window, &workspace, cx);
    for (select, keys) in [
        ("chatgpt-model-select", ["down", "enter"]),
        ("chatgpt-cap-select", ["down", "enter"]),
    ] {
        reveal(window, select, cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(select, cx);
        })
        .unwrap();
        cx.run_until_parked();
        for key in keys {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.press(key, cx);
            })
            .unwrap();
            cx.run_until_parked();
        }
    }
    let chosen = cx.update(|cx| {
        cx.stores()
            .settings()
            .read(cx)
            .preferences()
            .chatgpt_assist
            .clone()
    });
    assert_eq!(
        chosen.model.as_deref(),
        Some("gpt-6.2-astra"),
        "the next model is picked"
    );
    assert_eq!(chosen.daily_cap, 100, "the next cap is picked");
    assert_eq!(
        label(window, "chatgpt-usage-today", cx).as_deref(),
        Some("0 of 100 calls used today"),
        "the usage line shows the new cap"
    );
}

#[gpui_kit::test]
fn the_redaction_switch_puts_typesafe_behind_a_local_scrub(cx: &mut TestAppContext) {
    let (window, workspace) = open(cx);
    sign_in(window, cx);
    let recorder = Arc::new(Recorder(Mutex::new(Vec::new())));
    let offered = recorder.clone();
    cx.update(|cx| {
        triage_ui::TriageStoreExt::triage(&*cx)
            .unwrap()
            .update(cx, |store, cx| {
                store.offer(
                    "typesafe",
                    Some(offered as Arc<dyn triage::TriageProvider>),
                    cx,
                )
            })
    });
    cx.run_until_parked();
    recorder.0.lock().unwrap().clear();
    let calls_before = cx.update(|cx| {
        assist_ui::AssistExt::assist(cx)
            .unwrap()
            .read(cx)
            .budget()
            .used
    });
    turn_on(window, &workspace, &["redact-for-jev"], cx);
    let seen = recorder.0.lock().unwrap().clone();
    assert!(
        !seen.is_empty(),
        "TypeSafe is asked again through the scrub, whose answers are kept apart"
    );
    assert!(
        seen.iter()
            .any(|input| input.title.contains("Render review thread")),
        "the scrub keeps ordinary text: {seen:?}"
    );
    let calls_after = cx.update(|cx| {
        assist_ui::AssistExt::assist(cx)
            .unwrap()
            .read(cx)
            .budget()
            .used
    });
    assert_eq!(
        calls_after, calls_before,
        "the scrub runs on this Mac and spends no ChatGPT calls"
    );
}
