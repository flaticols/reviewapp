//! Renders Switchfold's screens with the sample workspace to PNG files, offscreen, in
//! light and dark mode, for comparison with the Sketch design.
//!
//! `cargo run -p screenshots_ui -- [--live] [--pr owner/name#N] [out-dir] [scene…]`
//!
//! `--live` renders the signed-in `gh` account's real pull requests instead of the sample;
//! `--pr` picks the pull request the review scenes open.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{AppContext as _, Entity, HeadlessAppContext, px, size};
use pr_model::{PullRequestKey, RepoSlug};
use review_model::ReviewVerdict;
use settings_model::Appearance;
use settings_ui::SettingsPageKind;
use workspace_ui::{Workspace, launch};

/// Every screen the tool can render.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scene {
    List,
    /// Settings › Accounts signed in to ChatGPT, with the plan's usage.
    AccountsChatGpt,
    /// Review with an agent for Codex on the ChatGPT plan: model, effort and usage.
    StartCodexChatGpt,
    /// Review with an agent for Codex before signing in with ChatGPT.
    StartCodexSignedOut,
    /// Settings › ChatGPT with features on.
    ChatGptSettings,
    /// The inbox with ChatGPT's one-line summaries.
    InboxSummaries,
    /// The review's right sidebar with ChatGPT's summary and push digest.
    ReviewSummary,
    /// A failed check's log, explained by ChatGPT.
    CheckExplained,
    /// Review with an agent, with ChatGPT's suggestion.
    SuggestedReview,
    /// A finding two agents reported, merged into one card.
    MergedFindings,
    /// The bell's list of agent reviews, open over two running reviews.
    BellReviews,
    Thread,
    /// The Approve confirmation popover.
    ApprovePopover,
    /// The merge panel, open from the title bar.
    MergePopover,
    /// The merge panel of a pull request that waits in the merge queue.
    MergeQueue,
    /// A pull request row's context menu.
    RowMenu,
    /// The list's Filter menu, open from the title bar.
    FilterMenu,
    /// The list grouped by milestone.
    ByMilestone,
    /// The list grouped by GitHub stack.
    ByStack,
    /// A pinned repository's context menu, with the color grid.
    RepoMenu,
    /// A file header's context menu.
    FileMenu,
    /// One commit picked in the commit menu.
    OneCommit,
    /// The Request review dialog.
    RequestReview,
    NewWorktree,
    /// The pull request popover from the title bar.
    TitlePopover,
    /// The thread with a picked code font and size.
    ThreadCodeFont,
    /// The thread in the Espresso dark and Islands Light palettes.
    ThreadEspresso,
    /// A description using most of GitHub Flavored Markdown.
    Markdown,
    /// The Unresolved filter: findings in triage order, with their tags.
    Unresolved,
    /// The thread scrolled to its first file.
    ThreadFirstFile,
    /// The review split side by side, then the right pane split top and bottom.
    SplitPanes,
    /// Find in pane, on the second match of a query.
    FindInPane,
    /// The thread with the right sidebar hidden to its strip of check icons.
    InspectorHidden,
    /// Lines selected by their numbers, with the question to an agent being written.
    AskLines,
    /// An agent's answer about selected lines, with the comment it suggests.
    AskAnswer,
    Submit,
    StartAgent,
    CheckLog,
    SignIn,
    Accounts,
    Repositories,
    Agents,
    /// Settings › Triage.
    Triage,
    Appearance,
    Keyboard,
    /// Settings › Keyboard scrolled to its Trackpad section.
    KeyboardTrackpad,
    /// The list after a trackpad pinch made the interface larger.
    ListPinched,
    Palette,
    /// Go to file with a fuzzy query typed.
    GoToFile,
    /// A diff line wider than its card, with the file's code scrolled sideways.
    LongLineScrolled,
    /// The same line with Wrap long lines on.
    LongLineWrapped,
    /// The split layout, scrolled sideways.
    LongLineSplit,
    /// The split layout with Wrap long lines on.
    LongLineSplitWrapped,
    AgentRun,
    /// The Reviews tab during the mock agent's run.
    ReviewsTab,
    AgentReply,
    /// A real review by the default agent, run to the end. Only with `--live`, and only
    /// when named, since it uses the agent's quota.
    LiveReview,
    /// The list with three pull requests in Switchfold's own merge queue, after its
    /// first tick.
    QueueSidebar,
}

impl Scene {
    const ALL: [Scene; 58] = [
        Self::MergedFindings,
        Self::ChatGptSettings,
        Self::InboxSummaries,
        Self::ReviewSummary,
        Self::CheckExplained,
        Self::SuggestedReview,
        Self::AccountsChatGpt,
        Self::StartCodexChatGpt,
        Self::StartCodexSignedOut,
        Self::BellReviews,
        Self::List,
        Self::QueueSidebar,
        Self::OneCommit,
        Self::RowMenu,
        Self::FilterMenu,
        Self::ByMilestone,
        Self::ByStack,
        Self::RepoMenu,
        Self::FileMenu,
        Self::RequestReview,
        Self::NewWorktree,
        Self::Thread,
        Self::ApprovePopover,
        Self::MergePopover,
        Self::MergeQueue,
        Self::TitlePopover,
        Self::ThreadCodeFont,
        Self::ThreadEspresso,
        Self::Markdown,
        Self::Unresolved,
        Self::ThreadFirstFile,
        Self::SplitPanes,
        Self::FindInPane,
        Self::InspectorHidden,
        Self::AskLines,
        Self::AskAnswer,
        Self::Submit,
        Self::StartAgent,
        Self::CheckLog,
        Self::SignIn,
        Self::Accounts,
        Self::Repositories,
        Self::Agents,
        Self::Triage,
        Self::Appearance,
        Self::Keyboard,
        Self::KeyboardTrackpad,
        Self::ListPinched,
        Self::Palette,
        Self::GoToFile,
        Self::LongLineScrolled,
        Self::LongLineWrapped,
        Self::LongLineSplit,
        Self::LongLineSplitWrapped,
        Self::AgentRun,
        Self::ReviewsTab,
        Self::AgentReply,
        Self::LiveReview,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::List => "01-list",
            Self::Thread => "02-thread",
            Self::ApprovePopover => "03b-approve-popover",
            Self::MergePopover => "03e-merge-popover",
            Self::MergeQueue => "03g-merge-queue",
            Self::RowMenu => "01c-row-menu",
            Self::FilterMenu => "01d-filter-menu",
            Self::ByMilestone => "01f-by-milestone",
            Self::ByStack => "01g-by-stack",
            Self::RepoMenu => "01e-repo-menu",
            Self::FileMenu => "02h-file-menu",
            Self::OneCommit => "02i-one-commit",
            Self::RequestReview => "03c-request-review",
            Self::NewWorktree => "03f-new-worktree",
            Self::TitlePopover => "02e-title-popover",
            Self::ThreadCodeFont => "02c-thread-code-font",
            Self::ThreadEspresso => "02g-thread-palettes",
            Self::Markdown => "02k-markdown",
            Self::Unresolved => "02l-unresolved",
            Self::ThreadFirstFile => "02d-thread-first-file",
            Self::SplitPanes => "02m-split-panes",
            Self::FindInPane => "02n-find-in-pane",
            Self::InspectorHidden => "02o-inspector-hidden",
            Self::AskLines => "02p-ask-lines",
            Self::AskAnswer => "02q-ask-answer",
            Self::LongLineScrolled => "02r-long-line-scrolled",
            Self::LongLineWrapped => "02s-long-line-wrapped",
            Self::LongLineSplit => "02t-long-line-split",
            Self::LongLineSplitWrapped => "02u-long-line-split-wrapped",
            Self::Submit => "03-submit",
            Self::StartAgent => "05a-start-agent",
            Self::CheckLog => "04-check-log",
            Self::SignIn => "06-sign-in",
            Self::Accounts => "07-accounts",
            Self::AccountsChatGpt => "07h-accounts-chatgpt",
            Self::StartCodexChatGpt => "05d-start-codex-chatgpt",
            Self::StartCodexSignedOut => "05e-start-codex-signed-out",
            Self::ChatGptSettings => "07i-chatgpt",
            Self::InboxSummaries => "01i-inbox-summaries",
            Self::ReviewSummary => "02v-review-summary",
            Self::CheckExplained => "04b-check-explained",
            Self::SuggestedReview => "05g-suggested-review",
            Self::MergedFindings => "05h-merged-findings",
            Self::BellReviews => "05f-bell-reviews",
            Self::Repositories => "07b-repositories",
            Self::Agents => "07c-agents",
            Self::Triage => "07f-triage",
            Self::Appearance => "07d-appearance",
            Self::Keyboard => "07e-keyboard",
            Self::KeyboardTrackpad => "07g-keyboard-trackpad",
            Self::ListPinched => "01h-list-pinched",
            Self::Palette => "08-palette",
            Self::GoToFile => "08b-go-to-file",
            Self::AgentRun => "05-agent-running",
            Self::ReviewsTab => "05b-reviews-tab",
            Self::AgentReply => "05c-agent-reply",
            Self::LiveReview => "09-live-review",
            Self::QueueSidebar => "01f-queue-sidebar",
        }
    }
}

/// What the agent of the ask scenes sends: an answer in two chunks around a file read,
/// then the comment it suggests.
fn asked_events() -> Vec<acp_client::AgentEvent> {
    use acp_client::{AgentEvent, RunOutcome};
    vec![
        AgentEvent::Connected {
            name: None,
            version: None,
        },
        AgentEvent::Message(
            "**So a push doesn't reset what you've read.** The old line replaced `self.blocks` wholesale, which dropped every block's viewed and collapsed state each time the author pushed."
                .into(),
        ),
        AgentEvent::Message(
            "\n\nThe loop keys each block by its path and hunk hash and only inserts the ones that aren't there yet:\n\n- an untouched hunk keeps its entry, and with it your place;\n- a changed hunk hashes differently, so it comes in as a new block;\n- nothing removes the entry of a hunk that no longer exists, so `self.blocks` only grows.\n\n`reanchor_threads` at `crates/review/src/thread.rs:204` then walks every entry, stale ones included."
                .into(),
        ),
        AgentEvent::Suggestion(
            "Blocks whose hunk is gone after a push stay in `self.blocks`. Should this retain only the keys in the new push?"
                .into(),
        ),
        AgentEvent::Finished(RunOutcome::Completed),
    ]
}

fn featured() -> PullRequestKey {
    PullRequestKey::new(RepoSlug::new("flaticols", "switchfold"), 482)
}

fn render(
    scene: Scene,
    appearance: Appearance,
    live: bool,
    pull_request: Option<&PullRequestKey>,
    out: &Path,
) -> anyhow::Result<PathBuf> {
    let text_system = gpui_kit::platform::current_platform(true).text_system();
    let mut cx =
        HeadlessAppContext::with_platform(text_system, Arc::new(widgets_ui::AppAssets), || {
            gpui_kit::platform::current_headless_renderer()
        });
    let home = if live {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
    } else {
        PathBuf::from("/Users/denis")
    };
    cx.update(|cx| {
        gpui_kit::init(cx);
        pr_list_ui::init(cx);
        review_thread_ui::init(cx);
        workspace_ui::init(cx);
        let mut data = if live {
            launch::live_data(&home)
        } else {
            launch::sample_data(&home)
        };
        data.settings_path = None;
        if scene == Scene::Markdown {
            let mut sample = fixtures::sample(pr_model::Timestamp::now(), &home);
            if let Some(detail) = sample
                .details
                .iter_mut()
                .find(|detail| detail.summary.key == featured())
            {
                detail.body = fixtures::KITCHEN_SINK.into();
                detail.timeline = vec![review_model::TimelineItem::Description];
            }
            data.source = Arc::new(github_api::FixtureSource::new(
                sample.pull_requests,
                sample.details,
            ));
        }
        if scene == Scene::SignIn {
            data.settings.accounts.clear();
        }
        let assist_scene = matches!(
            scene,
            Scene::ChatGptSettings
                | Scene::InboxSummaries
                | Scene::ReviewSummary
                | Scene::CheckExplained
                | Scene::SuggestedReview
        );
        if !live
            && (assist_scene || matches!(scene, Scene::AccountsChatGpt | Scene::StartCodexChatGpt))
        {
            data.chatgpt = Some(Arc::new(
                openai_account::ScriptedAccount::new(launch::sample_chatgpt_status())
                    .with_responder(launch::sample_chatgpt_answer)
                    .signed_in(),
            ));
        }
        if assist_scene {
            let assist = &mut data.settings.preferences.chatgpt_assist;
            assist.inbox_summaries = true;
            assist.push_digest = true;
            assist.explain_checks = true;
            assist.suggest_review = true;
            assist.merge_findings = true;
            data.settings.preferences.chatgpt_plan_welcomed = true;
        }
        if scene == Scene::CheckExplained {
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
        launch::install_stores(data, Some(home.clone()), cx);
        // Sample scenes show triage answers from the rule-based provider; live ones
        // use whatever the reviewer configured.
        if !live && let Some(store) = triage_ui::TriageStoreExt::triage(&*cx) {
            let provider: Arc<dyn triage::TriageProvider> =
                Arc::new(fixtures::SampleTriage::default());
            store.update(cx, |store, cx| store.set_provider(Some(provider), cx));
        }
        let mut look = settings_model::Preferences::default();
        look.appearance = appearance;
        if matches!(
            scene,
            Scene::List
                | Scene::RowMenu
                | Scene::FilterMenu
                | Scene::ByMilestone
                | Scene::ByStack
                | Scene::RepoMenu
        ) {
            look.group_pull_requests_by_milestone = scene == Scene::ByMilestone;
            look.group_pull_requests_by_stack = scene == Scene::ByStack;
            look.set_pinned("flaticols/switchfold", true);
            look.set_repository_color(
                "flaticols/switchfold",
                Some(settings_model::RepositoryColor::Blue),
            );
            look.set_repository_color(
                "flaticols/gathering-app",
                Some(settings_model::RepositoryColor::Green),
            );
            look.group_repositories_by_owner = scene == Scene::FilterMenu;
            use app_state_ui::StoresExt as _;
            let settings = cx.stores().settings().clone();
            let saved = look.clone();
            settings.update(cx, |settings, cx| {
                settings.update_preferences(cx, |p| *p = saved)
            });
        }
        if scene == Scene::QueueSidebar {
            use app_state_ui::StoresExt as _;
            cx.stores().settings().clone().update(cx, |settings, cx| {
                settings.update_preferences(cx, |p| {
                    for id in [
                        "flaticols/switchfold#482",
                        "flaticols/switchfold#479",
                        "flaticols/gathering-app#121",
                    ] {
                        p.set_queued(id, true);
                    }
                    p.set_repository_color(
                        "flaticols/switchfold",
                        Some(settings_model::RepositoryColor::Blue),
                    );
                    p.set_repository_color(
                        "flaticols/gathering-app",
                        Some(settings_model::RepositoryColor::Green),
                    );
                })
            });
            cx.stores()
                .merge_queue()
                .clone()
                .update(cx, |queue, cx| queue.tick(cx));
        }
        if scene == Scene::InspectorHidden {
            use app_state_ui::StoresExt as _;
            cx.stores().settings().clone().update(cx, |settings, cx| {
                settings.update_preferences(cx, |p| p.inspector_collapsed = true)
            });
        }
        if matches!(scene, Scene::LongLineWrapped | Scene::LongLineSplitWrapped) {
            use app_state_ui::StoresExt as _;
            cx.stores().settings().clone().update(cx, |settings, cx| {
                settings.update_preferences(cx, |p| p.wrap_diff_lines = true)
            });
        }
        if scene == Scene::ThreadEspresso {
            look.dark_theme = settings_model::DarkTheme::Espresso;
            look.light_theme = settings_model::LightTheme::IslandsLight;
        }
        if scene == Scene::ThreadCodeFont {
            look.code_font_family = Some("Courier New".into());
            look.code_font_size = Some(15.);
        }
        theme_ui::apply(&look, None, cx);
    });

    let workspace: Rc<RefCell<Option<Entity<Workspace>>>> = Rc::default();
    let built = workspace.clone();
    // The markdown sample is long; a tall window shows all of it.
    let height = if scene == Scene::Markdown {
        2000.
    } else {
        900.
    };
    let window = cx.open_window(size(px(1440.), px(height)), move |window, cx| {
        let view = cx.new(|cx| Workspace::new(window, cx));
        *built.borrow_mut() = Some(view.clone());
        cx.new(|cx| gpui_kit::base::Root::new(view, window, cx))
    })?;
    cx.run_until_parked();
    let workspace = workspace.borrow().clone().expect("workspace was built");

    let target = if let Some(key) = pull_request {
        key.clone()
    } else if live {
        cx.update(|cx| {
            use app_state_ui::StoresExt as _;
            let store = cx.stores().pull_requests().read(cx);
            store
                .pull_requests()
                .iter()
                .find(|pr| pr.is_in(pr_model::Inbox::ReviewRequested))
                .or(store.pull_requests().first())
                .map(|pr| pr.key.clone())
        })
        .unwrap_or_else(featured)
    } else if scene == Scene::MergeQueue {
        PullRequestKey::new(RepoSlug::new("flaticols", "gathering-app"), 118)
    } else {
        featured()
    };
    cx.update_window(window.into(), |_, window, cx| {
        let opens_review = matches!(
            scene,
            Scene::AgentRun
                | Scene::ReviewsTab
                | Scene::BellReviews
                | Scene::LiveReview
                | Scene::AgentReply
        ) || matches!(
            scene,
            Scene::Thread
                | Scene::ApprovePopover
                | Scene::MergePopover
                | Scene::MergeQueue
                | Scene::FileMenu
                | Scene::OneCommit
                | Scene::RequestReview
                | Scene::NewWorktree
                | Scene::TitlePopover
                | Scene::ThreadCodeFont
                | Scene::ThreadEspresso
                | Scene::Markdown
                | Scene::Unresolved
                | Scene::ThreadFirstFile
                | Scene::AskLines
                | Scene::AskAnswer
                | Scene::LongLineScrolled
                | Scene::LongLineWrapped
                | Scene::LongLineSplit
                | Scene::LongLineSplitWrapped
                | Scene::SplitPanes
                | Scene::GoToFile
                | Scene::FindInPane
                | Scene::InspectorHidden
                | Scene::Submit
                | Scene::StartAgent
                | Scene::StartCodexChatGpt
                | Scene::StartCodexSignedOut
                | Scene::ReviewSummary
                | Scene::CheckExplained
                | Scene::SuggestedReview
                | Scene::MergedFindings
                | Scene::CheckLog
        );
        if matches!(scene, Scene::StartCodexChatGpt | Scene::StartCodexSignedOut) {
            use app_state_ui::StoresExt as _;
            cx.stores()
                .settings()
                .clone()
                .update(cx, |settings, cx| settings.make_default_agent("codex", cx));
        }
        if opens_review {
            workspace.update(cx, |workspace, cx| {
                workspace.open_pull_request(target.clone(), window, cx)
            });
        }
        let page = match scene {
            Scene::Accounts | Scene::AccountsChatGpt => Some(SettingsPageKind::Accounts),
            Scene::ChatGptSettings => Some(SettingsPageKind::ChatGpt),
            Scene::Repositories => Some(SettingsPageKind::Repositories),
            Scene::Agents => Some(SettingsPageKind::AgentsAndEditor),
            Scene::Triage => Some(SettingsPageKind::Triage),
            Scene::Appearance => Some(SettingsPageKind::Appearance),
            Scene::Keyboard | Scene::KeyboardTrackpad => Some(SettingsPageKind::Keyboard),
            _ => None,
        };
        if let Some(page) = page {
            workspace.update(cx, |workspace, cx| {
                workspace.open_settings(page, window, cx)
            });
        }
    })?;
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| match scene {
        Scene::Submit => submit_review_ui::open(
            target.clone(),
            Some(ReviewVerdict::RequestChanges),
            window,
            cx,
        ),
        Scene::MergedFindings => {
            use app_state_ui::StoresExt as _;
            let store = cx.stores().pull_requests().clone();
            let primary = store.read(cx).loaded_detail(&featured()).and_then(|detail| {
                detail
                    .findings
                    .iter()
                    .find(|finding| finding.path.ends_with("hunk.rs"))
                    .cloned()
            });
            if let Some(primary) = primary {
                let duplicate = review_model::AgentFinding::new(
                    "codex-duplicate",
                    review_model::Actor::agent("Codex"),
                    primary.path.clone(),
                    primary.line + 1,
                    "Same race: render iterates the hunks while apply_push replaces them.",
                );
                store.update(cx, |store, cx| {
                    store.add_finding(&featured(), duplicate, cx);
                    store.merge_findings(&featured(), &[vec![primary.id.clone(), "codex-duplicate".into()]], cx);
                });
            }
            if let Some(review) = workspace.read(cx).review_view(cx) {
                review.update(cx, |review, cx| {
                    review.show_filter(review_thread_ui::TimelineFilter::Unresolved, cx)
                });
            }
        }
        Scene::CheckExplained => {
            check_log_ui::open(featured(), fixtures::SNAPSHOT_CHECK_ID.to_string(), window, cx);
            if let Some(assist) = assist_ui::AssistExt::assist(cx) {
                assist.update(cx, |assist, cx| {
                    assist.explain(&featured(), fixtures::SNAPSHOT_CHECK_ID, cx)
                });
            }
        }
        Scene::StartAgent
        | Scene::StartCodexChatGpt
        | Scene::StartCodexSignedOut
        | Scene::SuggestedReview => {
            if let Some(review) = workspace.read(cx).review_view(cx) {
                review.update(cx, |review, cx| review.open_agent_review(window, cx));
            }
        }
        Scene::CheckLog => check_log_ui::open(
            featured(),
            fixtures::SNAPSHOT_CHECK_ID.to_string(),
            window,
            cx,
        ),
        Scene::Palette => window.dispatch_action(Box::new(app_state_ui::actions::FocusSearch), cx),
        Scene::FindInPane => {
            use gpui_kit::test::TestWindowExt as _;
            window.render_frame(cx);
            window.press("cmd-f", cx);
            window.render_frame(cx);
            window.input("fn ", cx);
        }
        Scene::AskLines | Scene::AskAnswer => {
            use gpui_kit::test::TestWindowExt as _;
            cx.set_global(agent_review_ui::AgentLauncher::new(|_, _| {
                let (sender, receiver) = async_channel::unbounded();
                for event in asked_events() {
                    sender.try_send(event).ok();
                }
                (receiver, None)
            }));
            if let Some(review) = workspace.read(cx).review_view(cx) {
                review.update(cx, |review, cx| {
                    let first = review
                        .detail()
                        .and_then(|detail| detail.files.first())
                        .map(|file| file.path.clone());
                    if let Some(path) = first {
                        review.reveal_file(&path, cx);
                    }
                });
            }
            window.render_frame(cx);
            window.drag_to("gutter-137-137", "gutter-0-140", cx);
            window.render_frame(cx);
            window.input("Why keep the blocks the reviewer already saw?", cx);
            if scene == Scene::AskAnswer {
                window.press("cmd-enter", cx);
            }
        }
        Scene::GoToFile => {
            use gpui_kit::test::TestWindowExt as _;
            window.render_frame(cx);
            window.press("alt-shift-o", cx);
            window.render_frame(cx);
            window.input("rndr", cx);
        }
        Scene::RowMenu => {
            use gpui_kit::test::TestWindowExt as _;
            window.render_frame(cx);
            window.right_click("flaticols/switchfold#482", cx);
        }
        Scene::FilterMenu => {
            use gpui_kit::test::TestWindowExt as _;
            window.render_frame(cx);
            window.click("list-filter", cx);
        }
        Scene::KeyboardTrackpad => {
            use gpui_kit::InputEvent as _;
            use gpui_kit::test::TestWindowExt as _;
            window.render_frame(cx);
            let position = window.bounds().size.center();
            window.dispatch_event(
                gpui_kit::ScrollWheelEvent {
                    position,
                    delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-9000.))),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
        }
        Scene::ListPinched => {
            use gpui_kit::InputEvent as _;
            use gpui_kit::test::TestWindowExt as _;
            window.render_frame(cx);
            let position = window.bounds().size.center();
            for (delta, phase) in [
                (0., gpui_kit::TouchPhase::Started),
                (0.6, gpui_kit::TouchPhase::Moved),
            ] {
                window.dispatch_event(
                    gpui_kit::PinchEvent {
                        position,
                        delta,
                        phase,
                        ..Default::default()
                    }
                    .to_platform_input(),
                    cx,
                );
            }
        }
        Scene::RepoMenu => {
            use gpui_kit::test::TestWindowExt as _;
            window.render_frame(cx);
            // Sidebar rows are named section-row: section 1 is Pinned.
            window.right_click("1-0", cx);
        }
        Scene::LongLineScrolled
        | Scene::LongLineWrapped
        | Scene::LongLineSplit
        | Scene::LongLineSplitWrapped => {
            use gpui_kit::InputEvent as _;
            use gpui_kit::test::TestWindowExt as _;
            window.render_frame(cx);
            let split = matches!(
                scene,
                Scene::LongLineSplit | Scene::LongLineSplitWrapped
            );
            if split {
                window.click(("diff-mode", 1usize), cx);
                window.render_frame(cx);
            }
            if scene == Scene::LongLineWrapped {
                // A selection from inside the line above to the middle of the wrapped
                // line's last row of text shows how a wrapped selection is painted.
                let above = window.find("gutter-0-138").bounds();
                let wrapped = window.find("gutter-0-139").bounds();
                window.drag(
                    gpui_kit::point(above.right() + px(140.), above.center().y),
                    gpui_kit::point(wrapped.right() + px(260.), wrapped.bottom() - px(8.)),
                    cx,
                );
            }
            if matches!(scene, Scene::LongLineScrolled | Scene::LongLineSplit) {
                let gutter = if split { "split-new-140" } else { "gutter-0-140" };
                let gutter = window.find(gutter).bounds();
                let position = gpui_kit::point(gutter.right() + px(24.), gutter.center().y);
                window.dispatch_event(
                    gpui_kit::ScrollWheelEvent {
                        position,
                        delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(-9000.), px(0.))),
                        ..Default::default()
                    }
                    .to_platform_input(),
                    cx,
                );
            }
        }
        Scene::FileMenu => {
            use gpui_kit::test::TestWindowExt as _;
            window.render_frame(cx);
            window
                .within(gpui_kit::SharedString::from(
                    "file-crates/review/src/thread.rs",
                ))
                .right_click("toggle", cx);
        }
        Scene::OneCommit => {
            if let Some(review) = workspace.read(cx).review_view(cx) {
                review.update(cx, |review, cx| {
                    let sha = review
                        .detail()
                        .and_then(|detail| detail.commits.first())
                        .map(|commit| commit.sha.clone());
                    if let Some(sha) = sha {
                        review.show_commit(sha, cx);
                    }
                });
            }
        }
        Scene::RequestReview => {
            pr_actions_ui::open_request_review(target.clone(), window, cx);
        }
        Scene::NewWorktree => {
            use app_state_ui::StoresExt as _;
            let head_ref = cx
                .stores()
                .pull_requests()
                .read(cx)
                .pull_request(&target)
                .map(|pr| pr.head_ref.clone())
                .unwrap_or_default();
            let clone = cx
                .stores()
                .settings()
                .read(cx)
                .clone_path(target.repo())
                .map(|path| path.to_path_buf())
                .unwrap_or_else(|| home.join("Developer").join(target.repo().name()));
            pr_actions_ui::open_new_worktree(target.clone(), head_ref, clone, window, cx);
        }
        Scene::ApprovePopover
        | Scene::TitlePopover
        | Scene::MergePopover
        | Scene::MergeQueue => {
            use gpui_kit::test::TestWindowExt as _;
            window.render_frame(cx);
            window.click(
                match scene {
                    Scene::ApprovePopover => "approve",
                    Scene::MergePopover | Scene::MergeQueue => "merge",
                    _ => "pull-request-title",
                },
                cx,
            );
        }
        Scene::SplitPanes => {
            use gpui_kit::test::TestWindowExt as _;
            window.render_frame(cx);
            for key in ["ctrl-b", "%", "ctrl-b", "\""] {
                window.press(key, cx);
            }
            // Each pane on another file, as a reviewer comparing them would.
            if let Some(panes) = workspace.read(cx).review_panes() {
                let panes = panes.read(cx).panes();
                let files: Vec<String> = panes
                    .first()
                    .and_then(|pane| pane.read(cx).detail())
                    .map(|detail| detail.files.iter().map(|file| file.path.clone()).collect())
                    .unwrap_or_default();
                for (pane, path) in panes.iter().zip(files.iter().skip(1)) {
                    pane.update(cx, |pane, cx| pane.reveal_file(path, cx));
                }
            }
        }
        Scene::ThreadFirstFile => {
            if let Some(review) = workspace.read(cx).review_view(cx) {
                // With the sample data the first file holds tanya's thread and its reply box.
                review.update(cx, |review, cx| {
                    let first = review
                        .detail()
                        .and_then(|detail| detail.files.first())
                        .map(|file| file.path.clone());
                    if let Some(path) = first {
                        review.reveal_file(&path, cx);
                    }
                });
            }
        }
        Scene::AgentReply => {
            use acp_client::{AgentEvent, RunControl, RunOutcome};
            cx.set_global(agent_review_ui::AgentLauncher::new(|_, _| {
                let (sender, receiver) = async_channel::unbounded();
                for event in [
                    AgentEvent::Connected {
                        name: None,
                        version: None,
                    },
                    AgentEvent::Message(
                        "One question before I flag it: is `reanchor_threads` meant to run before `entry().or_insert`? If a hunk moves, its thread keeps the old anchor until the next push.".into(),
                    ),
                    AgentEvent::TurnEnded(RunOutcome::Completed),
                ] {
                    sender.try_send(event).ok();
                }
                let (control, _) = RunControl::scripted();
                (receiver, Some(control))
            }));
            let agent = settings_model::AgentConfig::new(
                "claude-code",
                "Claude Code",
                "claude-agent-acp",
                Vec::new(),
            );
            agent_review_ui::start_review(
                target.clone(),
                agent,
                agent_review_ui::StartOptions::new(),
                window,
                cx,
            );
        }
        Scene::AgentRun | Scene::ReviewsTab | Scene::BellReviews => {
            let bin = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf))
                .unwrap_or_default();
            let mut agent = settings_model::AgentConfig::new(
                "mock",
                "Claude Code",
                bin.join("acp-mock-agent").display().to_string(),
                Vec::new(),
            );
            agent.model = Some("deep".into());
            agent.effort = Some("high".into());
            let options = agent_review_ui::StartOptions::new()
                .with_findings_server(bin.join("acp-findings-server"));
            agent_review_ui::start_review(target.clone(), agent, options.clone(), window, cx);
            if matches!(scene, Scene::ReviewsTab | Scene::BellReviews) {
                let mut codex = settings_model::AgentConfig::new(
                    "mock-codex",
                    "Codex",
                    bin.join("acp-mock-agent").display().to_string(),
                    Vec::new(),
                );
                codex.model = Some("unsupported".into());
                agent_review_ui::start_review(target.clone(), codex, options, window, cx);
            }
        }
        _ => {}
    })?;
    cx.run_until_parked();
    if scene == Scene::StartAgent {
        // The dialog asks the real agent for its models, which takes a few seconds.
        for _ in 0..150 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            cx.run_until_parked();
        }
    }
    if scene == Scene::LiveReview {
        let started = cx.update_window(window.into(), |_, window, cx| {
            use app_state_ui::StoresExt as _;
            let agent = cx.stores().settings().read(cx).default_agent().cloned();
            agent.is_some_and(|agent| {
                agent_review_ui::start_review(
                    target.clone(),
                    agent,
                    agent_review_ui::StartOptions::new(),
                    window,
                    cx,
                )
            })
        })?;
        anyhow::ensure!(started, "the review couldn't start");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15 * 60);
        loop {
            std::thread::sleep(std::time::Duration::from_millis(250));
            cx.run_until_parked();
            let over = cx.update(|cx| {
                let runs = agent_review_ui::runs_for(&target, cx);
                let Some(run) = runs.first() else {
                    return true;
                };
                if run.read(cx).permission().is_some() {
                    run.update(cx, |run, cx| run.answer(acp_client::Decision::Deny, cx));
                }
                let run = run.read(cx);
                if run.state().is_over() {
                    eprintln!(
                        "{:?} after {:?}; transcript {:?}",
                        run.state(),
                        run.elapsed(),
                        run.log_path()
                    );
                    true
                } else {
                    false
                }
            });
            if over || std::time::Instant::now() > deadline {
                break;
            }
        }
        cx.update_window(window.into(), |_, _, cx| {
            if let Some(review) = workspace.read(cx).review_view(cx) {
                review.update(cx, |review, cx| {
                    review.show_filter(review_thread_ui::TimelineFilter::Reviews, cx)
                });
            }
        })?;
    }
    if scene == Scene::Unresolved {
        cx.run_until_parked();
        cx.update_window(window.into(), |_, _, cx| {
            if let Some(review) = workspace.read(cx).review_view(cx) {
                review.update(cx, |review, cx| {
                    review.show_filter(review_thread_ui::TimelineFilter::Unresolved, cx)
                });
            }
        })?;
    }
    if matches!(
        scene,
        Scene::AgentRun | Scene::ReviewsTab | Scene::BellReviews | Scene::AgentReply
    ) {
        // The mock agent runs as a real process; give it time to read files and ask.
        for _ in 0..if scene == Scene::AgentReply { 1 } else { 30 } {
            std::thread::sleep(std::time::Duration::from_millis(100));
            cx.run_until_parked();
        }
        cx.update_window(window.into(), |_, _, cx| {
            if let Some(review) = workspace.read(cx).review_view(cx) {
                review.update(cx, |review, cx| {
                    if matches!(scene, Scene::ReviewsTab | Scene::AgentReply) {
                        review.show_filter(review_thread_ui::TimelineFilter::Reviews, cx)
                    } else {
                        review.scroll_to_end(cx)
                    }
                });
            }
        })?;
    }
    if scene == Scene::BellReviews {
        cx.update_window(window.into(), |_, window, cx| {
            use gpui_kit::test::TestWindowExt as _;
            window.render_frame(cx);
            window.click("notifications", cx);
        })?;
        cx.run_until_parked();
    }
    // Overlay open animations run on wall-clock time; let them finish before capturing.
    for _ in 0..4 {
        std::thread::sleep(std::time::Duration::from_millis(150));
        cx.update_window(window.into(), |_, window, _| window.refresh())?;
        cx.run_until_parked();
    }

    let image = cx.capture_screenshot(window.into())?;
    let mode = match appearance {
        Appearance::Dark => "dark",
        _ => "light",
    };
    let source = if live { "-live" } else { "" };
    let path = out.join(format!("{}{source}-{mode}.png", scene.name()));
    image.save(&path)?;
    Ok(path)
}

fn main() -> anyhow::Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let live = args.iter().any(|arg| arg == "--live");
    args.retain(|arg| arg != "--live");
    let pull_request = match args.iter().position(|arg| arg == "--pr") {
        Some(ix) => {
            args.remove(ix);
            let arg = args.remove(ix);
            Some(
                launch::parse_pull_request_arg(&arg)
                    .ok_or_else(|| anyhow::anyhow!("--pr takes owner/name#number, not {arg}"))?,
            )
        }
        None => None,
    };
    let mut args = args.into_iter();
    let out = PathBuf::from(args.next().unwrap_or_else(|| "target/screenshots".into()));
    let only: Vec<String> = args.collect();
    std::fs::create_dir_all(&out)?;
    for appearance in [Appearance::Light, Appearance::Dark] {
        for scene in Scene::ALL {
            if !only.is_empty() && !only.iter().any(|name| scene.name().contains(name.as_str())) {
                continue;
            }
            if scene == Scene::LiveReview
                && (!live
                    || !only.iter().any(|n| n == "09-live-review")
                    || appearance == Appearance::Dark)
            {
                continue;
            }
            let path = render(scene, appearance, live, pull_request.as_ref(), &out)?;
            println!("{}", path.display());
        }
    }
    Ok(())
}
