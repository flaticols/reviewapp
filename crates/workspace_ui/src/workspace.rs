mod zed;

use app_state_ui::actions::{
    CloseWindow, FocusSearch, GoBack, OpenSettings, Quit, Refresh, ResetZoom, ZoomIn, ZoomOut,
};
use app_state_ui::{MergeQueueEvent, StoresExt as _};
use chrome_ui::{AppStatusBar, AppTitleBar, ReviewProgress};
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, KeyBinding, MouseButton, NavigationDirection, ParentElement as _, PinchEvent,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, TouchPhase, Window, div, prelude::FluentBuilder as _,
};
use haptics_ui::Haptic;
use pr_list_ui::{PullRequestList, PullRequestListEvent};
use pr_model::RepoSlug;
use review_thread_ui::{ReviewPanes, ReviewThreadEvent, ReviewThreadView};
use settings_model::{DEFAULT_FONT_SIZE, FONT_SIZES, display_path};
use settings_ui::{SettingsEvent, SettingsPageKind, SettingsView};
use sign_in_ui::{SignInEvent, SignInView};

const CONTEXT: &str = "Workspace";

/// OpenAI's Sign in with ChatGPT guidelines ask for this once, after the first sign-in
/// that enables plan use.
fn open_chatgpt_welcome(window: &mut Window, cx: &mut App) {
    use gpui_kit::component::dialog::DialogButtonProps;
    window.open_alert_dialog(cx, |alert, _, _| {
        alert
            .title("You’re using your ChatGPT plan")
            .description(
                "Codex reviews in Switchfold now count toward your ChatGPT plan’s usage. Manage usage and this app’s limit in ChatGPT settings.",
            )
            .button_props(DialogButtonProps::default().ok_text("Got it"))
    });
}

/// How much magnification a pinch adds up before the interface moves to its next size.
/// Four steps span every size, so a full spread of the fingers crosses most of them.
const PINCH_STEP: f32 = 0.25;

/// Registers window-level key bindings. Call once at startup, before menus.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-k", FocusSearch, None),
        KeyBinding::new("cmd-r", Refresh, None),
        KeyBinding::new("cmd-[", GoBack, Some(CONTEXT)),
        KeyBinding::new("cmd-=", ZoomIn, None),
        KeyBinding::new("cmd-+", ZoomIn, None),
        KeyBinding::new("cmd--", ZoomOut, None),
        KeyBinding::new("cmd-0", ResetZoom, None),
        KeyBinding::new("cmd-b", app_state_ui::actions::ToggleSidebar, Some(CONTEXT)),
        KeyBinding::new(
            "cmd-alt-b",
            app_state_ui::actions::ToggleInspector,
            Some(CONTEXT),
        ),
        KeyBinding::new(
            "cmd-shift-f",
            app_state_ui::actions::ToggleFocusMode,
            Some(CONTEXT),
        ),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
}

/// What the merge queue did, as a notification. Each pull request gets its own, so
/// news about one doesn't replace news about another.
fn merge_queue_notice(event: &MergeQueueEvent) -> Notification {
    let (kind, key, text) = match event {
        MergeQueueEvent::Merged(key) => (
            NotificationType::Success,
            key,
            format!("#{} merged", key.number()),
        ),
        MergeQueueEvent::Closed(key) => (
            NotificationType::Warning,
            key,
            format!("#{} was closed and left the merge queue", key.number()),
        ),
        MergeQueueEvent::Skipped(key, skip) => (
            NotificationType::Warning,
            key,
            format!("#{} skipped: {}", key.number(), skip.label()),
        ),
        MergeQueueEvent::Failed(key, message) => (
            NotificationType::Error,
            key,
            format!("#{}: {message}", key.number()),
        ),
    };
    let text = SharedString::from(text);
    let id = SharedString::from(format!("merge-queue-notice-{}", key.id()));
    Notification::new()
        .id1::<MergeQueueEvent>(id.clone())
        .with_type(kind)
        .content(move |_, _, _| {
            div()
                .id(id.clone())
                .aria_label(text.clone())
                .test_support()
                .text_sm()
                .child(text.clone())
                .into_any_element()
        })
}

/// The screen the window shows.
enum Route {
    SignIn(Entity<SignInView>),
    PullRequests,
    Review(Entity<ReviewPanes>),
    Settings(Entity<SettingsView>),
}

/// The window's root view: chrome around whichever screen is current.
pub struct Workspace {
    route: Route,
    pull_request_list: Entity<PullRequestList>,
    route_subscription: Option<Subscription>,
    entity: gpui_kit::WeakEntity<Self>,
    /// Magnification of the pinch in progress that has not yet moved the interface a size.
    pinched: f32,
    /// Agent runs the title bar's progress follows, by run.
    run_observers: std::collections::HashMap<gpui_kit::EntityId, Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    /// Creates the workspace showing the pull request list.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let pull_request_list = cx.new(|cx| PullRequestList::new(window, cx));
        let pull_requests = cx.stores().pull_requests().clone();
        let settings = cx.stores().settings().clone();
        let chatgpt = cx.stores().chatgpt().clone();
        let observed = vec![
            cx.observe(&pull_requests, |_, _, cx| cx.notify()),
            cx.observe_in(&chatgpt, window, |_, chatgpt, window, cx| {
                let welcome = chatgpt.update(cx, |chatgpt, _| chatgpt.take_welcome());
                let settings = cx.stores().settings().clone();
                if welcome && !settings.read(cx).preferences().chatgpt_plan_welcomed {
                    settings.update(cx, |settings, cx| {
                        settings.update_preferences(cx, |p| p.chatgpt_plan_welcomed = true)
                    });
                    open_chatgpt_welcome(window, cx);
                }
            }),
            cx.observe_window_activation(window, |_, window, cx| {
                if window.is_window_active() {
                    cx.stores()
                        .pull_requests()
                        .clone()
                        .update(cx, |store, cx| store.refresh_if_stale(cx));
                }
            }),
            cx.observe_in(&settings, window, |this, settings, window, cx| {
                let signed_out = settings.read(cx).accounts().is_empty();
                match (&this.route, signed_out) {
                    (Route::SignIn(_), false) => {
                        cx.stores()
                            .pull_requests()
                            .clone()
                            .update(cx, |store, cx| store.refresh(cx));
                        this.show_list(window, cx)
                    }
                    (Route::PullRequests | Route::Review(_), true) => this.show_sign_in(window, cx),
                    _ => cx.notify(),
                }
            }),
            cx.subscribe_in(
                &cx.stores().merge_queue().clone(),
                window,
                |_, _, event: &MergeQueueEvent, window, cx| {
                    window.push_notification(merge_queue_notice(event), cx)
                },
            ),
            cx.subscribe_in(
                &pull_request_list,
                window,
                |this, _, event: &PullRequestListEvent, window, cx| match event {
                    PullRequestListEvent::Open(key) => this.open_review(key.clone(), window, cx),
                    PullRequestListEvent::ReviewWithAgent(key) => {
                        this.open_review(key.clone(), window, cx);
                        if let Some(review) = this.review_view(cx) {
                            review.update(cx, |review, cx| review.open_agent_review(window, cx));
                        }
                    }
                    PullRequestListEvent::AddRepository => {
                        this.open_settings(SettingsPageKind::Repositories, window, cx)
                    }
                },
            ),
        ];
        window.focus(&pull_request_list.focus_handle(cx), cx);
        let mut workspace = Self {
            route: Route::PullRequests,
            pull_request_list,
            route_subscription: None,
            entity: cx.entity().downgrade(),
            pinched: 0.,
            run_observers: Default::default(),
            _subscriptions: observed,
        };
        if settings.read(cx).accounts().is_empty() {
            workspace.show_sign_in(window, cx);
        }
        workspace
    }

    fn show_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sign_in = cx.new(SignInView::new);
        self.route_subscription = Some(cx.subscribe_in(
            &sign_in,
            window,
            |this, _, event: &SignInEvent, window, cx| match event {
                SignInEvent::AddToken => {
                    this.open_settings(SettingsPageKind::Accounts, window, cx);
                    if let Route::Settings(settings) = &this.route {
                        settings.update(cx, |settings, cx| settings.add_token(window, cx));
                    }
                }
            },
        ));
        self.route = Route::SignIn(sign_in);
        cx.notify();
    }

    /// Opens Settings at `page`.
    pub fn open_settings(
        &mut self,
        page: SettingsPageKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Route::Settings(settings) = &self.route {
            settings.update(cx, |settings, cx| settings.open_page(page, cx));
            return;
        }
        let settings = cx.new(|cx| SettingsView::new(page, window, cx));
        self.route_subscription = Some(cx.subscribe_in(
            &settings,
            window,
            |this, _, event: &SettingsEvent, window, cx| match event {
                SettingsEvent::Back => {
                    let signed_out = cx.stores().settings().read(cx).accounts().is_empty();
                    if signed_out {
                        this.show_sign_in(window, cx)
                    } else {
                        this.show_list(window, cx)
                    }
                }
            },
        ));
        self.route = Route::Settings(settings);
        cx.notify();
    }

    fn current_repository(&self, cx: &App) -> Option<RepoSlug> {
        match &self.route {
            Route::PullRequests | Route::Settings(_) => {
                self.pull_request_list.read(cx).current_repository(cx)
            }
            Route::Review(review) => Some(review.read(cx).key().repo().clone()),
            Route::SignIn(_) => None,
        }
    }

    /// Lists review requests and mentions, newest first, in the palette.
    fn open_notifications(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use command_palette_ui::{IconName, PaletteEntry, PaletteGroup};
        let store = cx.stores().pull_requests().read(cx);
        let now = store.now();
        let mut waiting: Vec<&pr_model::PullRequest> = store
            .pull_requests()
            .iter()
            .filter(|pr| {
                pr.is_in(pr_model::Inbox::AllOpen)
                    && (pr.is_in(pr_model::Inbox::ReviewRequested)
                        || pr.is_in(pr_model::Inbox::Mentions))
            })
            .collect();
        waiting.sort_by_key(|pr| std::cmp::Reverse(pr.updated_at));
        let entries: Vec<PaletteEntry> = waiting
            .into_iter()
            .map(|pr| {
                let why = if pr.is_in(pr_model::Inbox::ReviewRequested) {
                    "Review requested"
                } else {
                    "Mentioned"
                };
                PaletteEntry::key(
                    format!(
                        "{why} · {} · #{} · {}",
                        pr.title,
                        pr.key.number(),
                        pr.updated_at.short_age(now)
                    ),
                    if pr.is_in(pr_model::Inbox::ReviewRequested) {
                        IconName::Eye
                    } else {
                        IconName::MessageSquare
                    },
                    format!("pr:{}", pr.key.id()),
                )
            })
            .collect();
        let workspace = cx.entity();
        let store = cx.stores().pull_requests().read(cx);
        let reviews: Vec<PaletteEntry> = agent_review_ui::all_runs(cx)
            .into_iter()
            .rev()
            .map(|run| {
                let run = run.read(cx);
                let key = run.key();
                let title = store
                    .pull_request(key)
                    .map(|pr| pr.title.clone())
                    .unwrap_or_else(|| key.repo().to_string());
                PaletteEntry::key(
                    format!(
                        "{} · {title} · #{} · {}",
                        run.agent().login,
                        key.number(),
                        run.status_line()
                    ),
                    if run.state().is_over() {
                        IconName::Check
                    } else {
                        IconName::Sparkles
                    },
                    format!("reviews:{}", key.id()),
                )
            })
            .collect();
        let mut groups = Vec::new();
        if !reviews.is_empty() {
            groups.push(PaletteGroup::new("Agent reviews", reviews));
        }
        groups.push(PaletteGroup::new("Waiting on you", entries));
        command_palette_ui::open(
            groups,
            move |key, window, cx| {
                workspace.update(cx, |this, cx| this.confirm_palette(&key, window, cx))
            },
            window,
            cx,
        );
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use command_palette_ui::{IconName, PaletteEntry, PaletteGroup};
        if matches!(self.route, Route::SignIn(_)) {
            return;
        }
        let store = cx.stores().pull_requests().read(cx);
        let pull_requests: Vec<PaletteEntry> = store
            .pull_requests()
            .iter()
            .filter(|pr| pr.is_in(pr_model::Inbox::AllOpen))
            .map(|pr| {
                PaletteEntry::key(
                    format!(
                        "{} · #{} {}",
                        pr.title,
                        pr.key.number(),
                        pr.key.repo().name()
                    ),
                    IconName::GitPullRequest,
                    format!("pr:{}", pr.key.id()),
                )
                .keywords([pr.author.clone(), pr.head_ref.clone()])
            })
            .collect();
        let files: Vec<PaletteEntry> = match &self.route {
            Route::Review(review) => review
                .read(cx)
                .focused_view()
                .read(cx)
                .detail()
                .map(|detail| {
                    detail
                        .files
                        .iter()
                        .map(|file| {
                            PaletteEntry::key(
                                file.path.clone(),
                                IconName::FileCode,
                                format!("file:{}", file.path),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let mut commands = vec![
            PaletteEntry::action("Refresh", IconName::RefreshCw, Box::new(Refresh)),
            PaletteEntry::action("Settings…", IconName::Settings, Box::new(OpenSettings)),
            PaletteEntry::action(
                "Make the interface larger",
                IconName::Plus,
                Box::new(ZoomIn),
            ),
            PaletteEntry::action(
                "Make the interface smaller",
                IconName::Minus,
                Box::new(ZoomOut),
            ),
        ];
        if matches!(self.route, Route::Review(_)) {
            commands.splice(
                0..0,
                [
                    PaletteEntry::action(
                        "Submit review…",
                        IconName::Send,
                        Box::new(app_state_ui::actions::SubmitReview),
                    ),
                    PaletteEntry::action(
                        "Review with agent…",
                        IconName::Sparkles,
                        Box::new(app_state_ui::actions::ReviewWithAgent),
                    ),
                    PaletteEntry::action(
                        "Open in Zed",
                        IconName::ExternalLink,
                        Box::new(app_state_ui::actions::OpenInZed),
                    ),
                    PaletteEntry::action(
                        "Back to pull requests",
                        IconName::ArrowLeft,
                        Box::new(GoBack),
                    ),
                ],
            );
        }
        let workspace = cx.entity();
        command_palette_ui::open(
            vec![
                PaletteGroup::new("Files", files),
                PaletteGroup::new("Pull requests", pull_requests),
                PaletteGroup::new("Commands", commands),
            ],
            move |key, window, cx| {
                workspace.update(cx, |this, cx| this.confirm_palette(&key, window, cx));
            },
            window,
            cx,
        );
    }

    fn confirm_palette(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = key.strip_prefix("reviews:") {
            let found = agent_review_ui::all_runs(cx)
                .into_iter()
                .map(|run| run.read(cx).key().clone())
                .find(|key| key.id() == id);
            if let Some(found) = found {
                self.open_pull_request(found, window, cx);
                if let Some(review) = self.review_view(cx) {
                    review.update(cx, |review, cx| {
                        review.show_filter(review_thread_ui::TimelineFilter::Reviews, cx)
                    });
                }
            }
        } else if let Some(id) = key.strip_prefix("pr:") {
            let found = cx
                .stores()
                .pull_requests()
                .read(cx)
                .pull_requests()
                .iter()
                .find(|pr| pr.key.id() == id)
                .map(|pr| pr.key.clone());
            if let Some(found) = found {
                self.open_pull_request(found, window, cx);
            }
        } else if let Some(path) = key.strip_prefix("file:")
            && let Route::Review(review) = &self.route
        {
            review
                .read(cx)
                .focused_view()
                .update(cx, |review, cx| review.reveal_file(path, cx));
        }
    }

    /// Lists the open review's files; the picked one scrolls the focused pane to it.
    fn go_to_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.review_view(cx) else {
            return;
        };
        let paths = review
            .read(cx)
            .detail()
            .map(|detail| detail.files.iter().map(|f| f.path.clone().into()).collect())
            .unwrap_or_default();
        let workspace = cx.entity();
        command_palette_ui::open_files(
            paths,
            move |path, window, cx| {
                workspace.update(cx, |this, cx| {
                    this.confirm_palette(&format!("file:{path}"), window, cx)
                })
            },
            window,
            cx,
        );
    }

    /// The focused pane of the open review, if any.
    pub fn review_view(&self, cx: &App) -> Option<Entity<ReviewThreadView>> {
        self.review_panes()
            .map(|panes| panes.read(cx).focused_view())
    }

    /// The open review's panes, if any.
    #[doc(hidden)]
    pub fn review_panes(&self) -> Option<Entity<ReviewPanes>> {
        match &self.route {
            Route::Review(panes) => Some(panes.clone()),
            _ => None,
        }
    }

    /// The pull request whose review is open, if any.
    pub fn reviewing(&self, cx: &App) -> Option<pr_model::PullRequestKey> {
        match &self.route {
            Route::Review(review) => Some(review.read(cx).key().clone()),
            _ => None,
        }
    }

    /// The pull request list.
    pub fn pull_request_list(&self) -> &Entity<PullRequestList> {
        &self.pull_request_list
    }

    /// Selects `key` in the list and opens its review.
    pub fn open_pull_request(
        &mut self,
        key: pr_model::PullRequestKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pull_request_list
            .update(cx, |list, cx| list.select(key.clone(), cx));
        self.open_review(key, window, cx);
    }

    fn open_review(
        &mut self,
        key: pr_model::PullRequestKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let review = cx.new(|cx| ReviewPanes::new(key, window, cx));
        let subscription = cx.subscribe_in(
            &review,
            window,
            |this, _, event: &ReviewThreadEvent, window, cx| match event {
                ReviewThreadEvent::Back => this.show_list(window, cx),
                ReviewThreadEvent::Open(key) => {
                    let key = key.clone();
                    this.pull_request_list
                        .update(cx, |list, cx| list.select(key.clone(), cx));
                    this.open_review(key, window, cx)
                }
                ReviewThreadEvent::ViewChanged => {}
            },
        );
        // The title bar draws from the focused pane, so a change in the panes redraws it.
        let redraw = cx.observe(&review, |_, _, cx| cx.notify());
        self.route_subscription = Some(Subscription::join(subscription, redraw));
        window.focus(&review.focus_handle(cx), cx);
        self.route = Route::Review(review);
        cx.notify();
    }

    fn show_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if cx.stores().settings().read(cx).accounts().is_empty() {
            return self.show_sign_in(window, cx);
        }
        self.route = Route::PullRequests;
        self.route_subscription = None;
        window.focus(&self.pull_request_list.focus_handle(cx), cx);
        cx.notify();
    }

    fn zoom(&mut self, step: Option<isize>, window: &mut Window, cx: &mut Context<Self>) {
        let settings = cx.stores().settings().clone();
        let current = settings.read(cx).preferences().font_size;
        let next = match step {
            None => DEFAULT_FONT_SIZE,
            Some(step) => {
                let ix = FONT_SIZES
                    .iter()
                    .position(|size| *size >= current)
                    .unwrap_or(FONT_SIZES.len() - 1) as isize;
                FONT_SIZES[(ix + step).clamp(0, FONT_SIZES.len() as isize - 1) as usize]
            }
        };
        settings.update(cx, |settings, cx| {
            settings.update_preferences(cx, |preferences| preferences.font_size = next)
        });
        let preferences = settings.read(cx).preferences().clone();
        theme_ui::apply(&preferences, Some(window), cx);
    }

    /// Steps the interface size as a trackpad pinch spreads or closes, with a haptic tick
    /// for each size it moves.
    fn pinch(&mut self, event: &PinchEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Reset at the start, not the end: macOS reports a cancelled pinch without an
        // ended phase, and its leftover would carry into the next gesture.
        if event.phase == TouchPhase::Started {
            self.pinched = 0.;
        }
        self.pinched += event.delta;
        let steps = (self.pinched / PINCH_STEP).trunc();
        if steps == 0. {
            return;
        }
        self.pinched -= steps * PINCH_STEP;
        let font_size = |cx: &App| cx.stores().settings().read(cx).preferences().font_size;
        let before = font_size(cx);
        self.zoom(Some(steps as isize), window, cx);
        if font_size(cx) == before {
            // At the largest or smallest size: drop the excess so that reversing the
            // pinch responds at once.
            self.pinched = 0.;
        } else {
            haptics_ui::perform(Haptic::LevelChange, cx);
        }
    }

    fn render_title_bar(&self, cx: &App) -> AppTitleBar {
        let settings = cx.stores().settings().read(cx);
        let location: SharedString = match self.current_repository(cx) {
            Some(repo) => format!("{} / {}", repo.owner(), repo.name()).into(),
            None => "Switchfold".into(),
        };
        let workspace = self.entity.clone();
        let running = agent_review_ui::running_runs(cx);
        let fraction = if running.is_empty() {
            0.
        } else {
            running
                .iter()
                .map(|run| run.read(cx).fraction())
                .sum::<f32>()
                / running.len() as f32
        };
        let mut title_bar = AppTitleBar::new(location)
            .on_notifications(move |_, window, cx| {
                if let Some(workspace) = workspace.upgrade() {
                    workspace.update(cx, |this, cx| this.open_notifications(window, cx));
                }
            })
            .reviews(ReviewProgress {
                running: running.len(),
                fraction,
            });
        match &self.route {
            Route::PullRequests => {
                let open = !self.pull_request_list.read(cx).is_sidebar_collapsed();
                title_bar = title_bar
                    .sidebar_open(open)
                    .title(pr_list_ui::ListTitle::new(self.pull_request_list.clone()))
                    .actions(pr_list_ui::ListActions::new(self.pull_request_list.clone()));
            }
            Route::SignIn(_) => {
                return title_bar.without_sidebar_toggle().without_account();
            }
            Route::Review(panes) => {
                let view = panes.read(cx).focused_view();
                let layout = review_thread_ui::ReviewLayout::get(cx);
                let workspace = self.entity.clone();
                title_bar = title_bar
                    .on_back(
                        self.pull_request_list.read(cx).title(cx),
                        move |_, window, cx| {
                            if let Some(workspace) = workspace.upgrade() {
                                workspace.update(cx, |this, cx| this.show_list(window, cx));
                            }
                        },
                    )
                    .sidebar_open(layout.outline)
                    .inspector_open(layout.inspector)
                    .title(review_thread_ui::PullRequestTitle::new(view.clone()))
                    .actions(review_thread_ui::ReviewActions::new(view))
            }
            Route::Settings(_) => title_bar = title_bar.without_sidebar_toggle(),
        }
        match settings.viewer() {
            Some(viewer) => title_bar.viewer(viewer.display_name().to_string()),
            None => title_bar,
        }
    }

    fn render_status_bar(&self, cx: &App) -> AppStatusBar {
        let stores = cx.stores();
        let settings = stores.settings().read(cx);
        let pull_requests = stores.pull_requests().read(cx);
        let mut bar = AppStatusBar::new();
        if let Some(repo) = self.current_repository(cx)
            && let Some(path) = settings.clone_path(&repo)
        {
            bar = bar.clone_path(display_path(path, settings.home()));
        }
        let selected = match &self.route {
            Route::Review(review) => Some(review.read(cx).key().clone()),
            _ => self.pull_request_list.read(cx).selected().cloned(),
        };
        if let Some(pr) = selected.and_then(|key| pull_requests.pull_request(&key)) {
            bar = bar.branch(pr.head_ref.clone());
        }
        if let Some(synced) = pull_requests.last_synced() {
            bar = bar.sync(format!(
                "Synced {}",
                synced.minutes_age(pull_requests.now())
            ));
        }
        if let Some(agent) = settings.default_agent() {
            let state = match settings.agent_availability(&agent.id) {
                Some(availability) if availability.is_launchable() => "ready",
                Some(_) => "not installed",
                None => "checking…",
            };
            bar = bar.agent(format!("{} · {state}", agent.name));
        }
        if let Some(viewer) = settings.viewer() {
            bar = bar.account(viewer.login.clone());
        }
        bar
    }

    fn render_route(&self) -> AnyElement {
        match &self.route {
            Route::SignIn(sign_in) => sign_in.clone().into_any_element(),
            Route::PullRequests => self.pull_request_list.clone().into_any_element(),
            Route::Review(review) => review.clone().into_any_element(),
            Route::Settings(settings) => settings.clone().into_any_element(),
        }
    }
}

impl Workspace {
    /// Follows every agent run so the title bar's progress moves with them, and lets go
    /// of runs that were dismissed.
    fn observe_runs(&mut self, cx: &mut Context<Self>) {
        let runs = agent_review_ui::all_runs(cx);
        self.run_observers
            .retain(|id, _| runs.iter().any(|run| run.entity_id() == *id));
        for run in runs {
            self.run_observers
                .entry(run.entity_id())
                .or_insert_with(|| cx.observe(&run, |_, _, cx| cx.notify()));
        }
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.observe_runs(cx);
        v_flex()
            .size_full()
            .key_context(CONTEXT)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(
                cx.listener(|this, _: &app_state_ui::actions::ToggleSidebar, _, cx| {
                    // The list handles its own sidebar before the action reaches here.
                    if matches!(this.route, Route::Review(_)) {
                        review_thread_ui::ReviewLayout::toggle_outline(cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &app_state_ui::actions::ToggleInspector, _, cx| {
                    if matches!(this.route, Route::Review(_)) {
                        review_thread_ui::ReviewLayout::toggle_inspector(cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &app_state_ui::actions::ToggleFocusMode, _, cx| {
                    if matches!(this.route, Route::Review(_)) {
                        review_thread_ui::ReviewLayout::toggle_focus(cx);
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &ZoomIn, window, cx| this.zoom(Some(1), window, cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, window, cx| this.zoom(Some(-1), window, cx)))
            .on_action(cx.listener(|this, _: &ResetZoom, window, cx| this.zoom(None, window, cx)))
            .on_pinch(cx.listener(Self::pinch))
            // A three-finger swipe arrives as the mouse's back button. It takes the same
            // path as Cmd-[, so it keeps a draft that Escape would keep.
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                |_, window, cx| window.dispatch_action(Box::new(GoBack), cx),
            )
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(
                cx.listener(|this, _: &FocusSearch, window, cx| this.open_palette(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &app_state_ui::actions::GoToFile, window, cx| {
                    this.go_to_file(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                this.open_settings(SettingsPageKind::Accounts, window, cx)
            }))
            .on_action(cx.listener(|this, _: &GoBack, window, cx| {
                if matches!(this.route, Route::Settings(_)) {
                    this.show_list(window, cx);
                }
            }))
            .child(self.render_title_bar(cx))
            .child(div().flex_1().min_h_0().child(self.render_route()))
            .when(!matches!(self.route, Route::SignIn(_)), |this| {
                this.child(self.render_status_bar(cx))
            })
    }
}
