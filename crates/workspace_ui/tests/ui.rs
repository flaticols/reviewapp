//! UI integration tests: the real workspace with the sample data, driven by native
//! pointer and keyboard events.

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, px, size};
use pr_model::{PullRequestKey, RepoSlug};
use review_model::{ReviewVerdict, ReviewerState, TimelineItem};
use workspace_ui::{Workspace, launch};

fn featured() -> PullRequestKey {
    PullRequestKey::new(RepoSlug::new("flaticols", "switchfold"), 482)
}

fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Workspace>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        pr_list_ui::init(cx);
        review_thread_ui::init(cx);
        workspace_ui::init(cx);
        let home = std::path::PathBuf::from("/Users/test");
        launch::install_stores(launch::sample_data(&home), Some(home), cx);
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

fn open_featured(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Workspace>) {
    let (window, workspace) = open(cx);
    cx.update_window(window, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_pull_request(featured(), window, cx)
        });
    })
    .unwrap();
    cx.run_until_parked();
    (window, workspace)
}

/// Waits for overlay open animations, which run on wall-clock time, to bring `id` to
/// rest, so pointer events land where the control will stay.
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

#[gpui_kit::test]
fn keyboard_opens_a_pull_request_and_escape_returns(cx: &mut TestAppContext) {
    let (window, workspace) = open(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("down", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let opened = cx.update(|cx| workspace.read(cx).reviewing(cx));
    assert_eq!(opened, Some(featured()), "the first review request opens");

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| workspace.read(cx).reviewing(cx)), None);
}

#[gpui_kit::test]
fn ctrl_b_percent_splits_the_open_review(cx: &mut TestAppContext) {
    let (window, workspace) = open_featured(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("ctrl-b", cx);
        window.press("%", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let panes = cx.update(|cx| {
        workspace
            .read(cx)
            .review_panes()
            .map(|panes| panes.read(cx).pane_count())
    });
    assert_eq!(panes, Some(2));
}

#[gpui_kit::test]
fn cmd_b_hides_the_shared_tree_and_remembers_it(cx: &mut TestAppContext) {
    use app_state_ui::StoresExt as _;
    let (window, _) = open_featured(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(on_screen(window, "outline"), "the tree shows at first");
        window.press("cmd-b", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!on_screen(window, "outline"), "⌘B hides the tree");
    })
    .unwrap();
    let collapsed = cx.update(|cx| {
        cx.stores()
            .settings()
            .read(cx)
            .preferences()
            .outline_collapsed
    });
    assert!(collapsed, "hiding the tree is remembered");
}

#[gpui_kit::test]
fn viewed_checkbox_marks_the_file(cx: &mut TestAppContext) {
    let (window, _) = open_featured(cx);
    let path = "crates/review/src/thread.rs";
    let viewed = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            use app_state_ui::StoresExt as _;
            cx.stores()
                .pull_requests()
                .read(cx)
                .loaded_detail(&featured())
                .map(|detail| detail.is_viewed(path))
        })
    };
    assert_eq!(viewed(cx), Some(false));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window
            .within(gpui_kit::SharedString::from(format!("file-{path}")))
            .click("viewed", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(viewed(cx), Some(true));
}

#[gpui_kit::test]
fn approving_through_the_dialog_updates_reviewers_and_timeline(cx: &mut TestAppContext) {
    let (window, _) = open_featured(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("submit-review", cx);
    })
    .unwrap();
    settle(window, "verdict-Approve", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("verdict-Approve", cx);
        assert_eq!(window.find("verdict-Approve").checked(), Some(true));
        assert_eq!(window.find("verdict-Comment").checked(), Some(false));
        window.click("submit", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        use app_state_ui::StoresExt as _;
        let store = cx.stores().pull_requests().read(cx);
        let detail = store
            .loaded_detail(&featured())
            .expect("detail stays loaded");
        let viewer = detail.reviewers.iter().find(|r| r.is_viewer).unwrap();
        assert_eq!(viewer.state, ReviewerState::Approved);
        assert!(matches!(
            detail.timeline.last(),
            Some(TimelineItem::Reviewed {
                verdict: ReviewVerdict::Approve,
                ..
            })
        ));
        assert!(
            detail
                .threads
                .iter()
                .flat_map(|t| &t.comments)
                .all(|c| !c.is_pending)
        );
    });
}

#[gpui_kit::test]
fn escape_in_the_composer_keeps_the_review_and_its_draft(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;
    let (window, workspace) = open_featured(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("description-reply", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        assert!(window.has_focused_input(cx), "Reply focuses the composer");
        window.input("Looks right", cx);
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| workspace.read(cx).reviewing(cx)),
        Some(featured()),
        "the review stays open"
    );
    cx.update_window(window, |_, window, cx| {
        assert!(!window.has_focused_input(cx), "Escape leaves the composer");
        window.render_frame(cx);
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| workspace.read(cx).reviewing(cx)), None);
}

/// Each pane's top file, first halves before second halves.
fn pane_files(workspace: &Entity<Workspace>, cx: &mut TestAppContext) -> Vec<Option<String>> {
    cx.update(|cx| {
        let panes = workspace.read(cx).review_panes().expect("review open");
        let panes = panes.read(cx).panes();
        panes
            .iter()
            .map(|pane| pane.read(cx).pane_state().scroll.file)
            .collect()
    })
}

#[gpui_kit::test]
fn alt_shift_o_jumps_the_focused_pane_to_a_fuzzy_match(cx: &mut TestAppContext) {
    let (window, workspace) = open_featured(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("ctrl-b", cx);
        window.press("%", cx);
        window.render_frame(cx);
        window.press("alt-shift-o", cx);
    })
    .unwrap();
    settle(window, "go-to-file", cx);
    let before = pane_files(&workspace, cx);
    // The query reaches the list after this update ends, so Enter goes in the next one.
    cx.update_window(window, |_, window, cx| window.input("rndr", cx))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("go-to-file").is_none(),
            "picking a file closes go-to-file"
        );
    })
    .unwrap();
    assert_eq!(
        pane_files(&workspace, cx),
        vec![
            before[0].clone(),
            Some("crates/review/src/render.rs".into())
        ],
        "only the focused pane jumps"
    );
}

#[gpui_kit::test]
fn alt_shift_o_types_in_the_composer(cx: &mut TestAppContext) {
    let (window, _) = open_featured(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("description-reply", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.press("alt-shift-o", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("go-to-file").is_none(),
            "go-to-file stays shut while typing"
        );
    })
    .unwrap();
}

/// Opens find in the focused pane and searches for `query`.
fn find_text(window: AnyWindowHandle, query: &str, cx: &mut TestAppContext) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("cmd-f", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let query = query.to_string();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.input(&query, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn press_and_render(window: AnyWindowHandle, key: &str, cx: &mut TestAppContext) {
    let key = key.to_string();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press(&key, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

/// The find bar's count, as painted.
fn find_count(window: AnyWindowHandle, cx: &mut TestAppContext) -> String {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window
            .find("find-count")
            .label()
            .unwrap_or_default()
            .to_string()
    })
    .unwrap()
}

#[gpui_kit::test]
fn cmd_f_counts_and_steps_through_matches(cx: &mut TestAppContext) {
    let (window, _) = open_featured(cx);
    find_text(window, "fn ", cx);
    press_and_render(window, "enter", cx);
    let count = find_count(window, cx);
    assert!(
        count.starts_with("2 of "),
        "Enter steps to the second match: {count}"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let current = window.find("find-match-current");
        assert!(
            current.visible(),
            "the current match is on screen: {:?}",
            current.bounds()
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn shift_enter_wraps_to_the_last_match(cx: &mut TestAppContext) {
    let (window, _) = open_featured(cx);
    find_text(window, "fn ", cx);
    press_and_render(window, "shift-enter", cx);
    let count = find_count(window, cx);
    let total = count.rsplit(' ').next().unwrap_or_default().to_string();
    assert_eq!(
        count,
        format!("{total} of {total}"),
        "⇧Enter from the first wraps to the last"
    );
}

#[gpui_kit::test]
fn escape_closes_find_and_keeps_the_review(cx: &mut TestAppContext) {
    let (window, workspace) = open_featured(cx);
    find_text(window, "fn ", cx);
    press_and_render(window, "escape", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!on_screen(window, "find-bar"), "Escape closes find");
    })
    .unwrap();
    assert_eq!(
        cx.update(|cx| workspace.read(cx).reviewing(cx)),
        Some(featured()),
        "the review stays open"
    );
}

#[gpui_kit::test]
fn switching_tabs_reruns_find(cx: &mut TestAppContext) {
    let (window, _) = open_featured(cx);
    find_text(window, "hunk hash", cx);
    let everything = find_count(window, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(("timeline-filter", 2usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let changes = find_count(window, cx);
    assert_ne!(everything, changes, "Changes drops the description's match");
}

#[gpui_kit::test]
fn find_matches_comment_text(cx: &mut TestAppContext) {
    let (window, _) = open_featured(cx);
    find_text(window, "pick up its thread", cx);
    assert_eq!(find_count(window, cx), "1 of 1");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.find("find-match-current").visible(),
            "the comment is outlined"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_check_opens_its_log_and_escape_closes_only_the_sheet(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;
    let (window, workspace) = open_featured(cx);
    let row = format!("inspector-check-{}", fixtures::SNAPSHOT_CHECK_ID);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(gpui_kit::SharedString::from(row), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        assert!(window.has_active_sheet(cx), "the check log opens");
        window.render_frame(cx);
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        assert!(!window.has_active_sheet(cx), "Escape closes the sheet");
    })
    .unwrap();
    assert_eq!(
        cx.update(|cx| workspace.read(cx).reviewing(cx)),
        Some(featured()),
        "the review stays open under the sheet"
    );
}

#[gpui_kit::test]
fn hiding_the_inspector_is_remembered_and_leaves_check_icons(cx: &mut TestAppContext) {
    use app_state_ui::StoresExt as _;
    use gpui_kit::component::WindowExt as _;
    let (window, _) = open_featured(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, "inspector"),
            "the inspector shows at first"
        );
        window.click("toggle-inspector", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let collapsed = cx.update(|cx| {
        cx.stores()
            .settings()
            .read(cx)
            .preferences()
            .inspector_collapsed
    });
    assert!(collapsed, "hiding the inspector is remembered");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            !on_screen(window, "inspector"),
            "the inspector leaves the screen"
        );
        let icon = window.find(check_rail_icon());
        assert!(icon.visible(), "its check icons stay on screen");
        assert!(
            window.viewport_size().width - icon.bounds().right() < px(24.),
            "the icons sit at the window's right edge: {:?}",
            icon.bounds()
        );
        window.click(check_rail_icon(), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        assert!(
            window.has_active_sheet(cx),
            "a folded check's icon opens its log"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_title_bar_holds_the_only_inspector_toggle_at_its_right_end(cx: &mut TestAppContext) {
    let (window, _) = open_featured(cx);
    for inspector_shown in [true, false, true] {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                on_screen(window, "inspector"),
                inspector_shown,
                "the title bar's toggle shows and hides the inspector"
            );
            assert_eq!(
                on_screen(window, check_rail_icon()),
                !inspector_shown,
                "the check rail stands in for the hidden inspector"
            );
            let toggle = window.find("toggle-inspector");
            assert!(toggle.visible(), "the toggle stays in the title bar");
            for earlier in ["toggle-focus", "notifications"] {
                assert!(
                    toggle.bounds().left() >= window.find(earlier).bounds().right(),
                    "the toggle sits right of {earlier}: {:?}",
                    toggle.bounds()
                );
            }
            assert!(
                window.viewport_size().width - toggle.bounds().right() < px(24.),
                "the toggle ends the title bar: {:?}",
                toggle.bounds()
            );
            for duplicate in ["collapse-inspector", "expand-inspector"] {
                assert!(
                    window.try_find(duplicate).is_none(),
                    "{duplicate} duplicates the title bar's toggle (inspector shown: {inspector_shown})"
                );
            }
            window.click("toggle-inspector", cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn back_sits_after_the_traffic_lights_and_returns_to_the_list(cx: &mut TestAppContext) {
    let (window, workspace) = open_featured(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("toggle-sidebar", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!on_screen(window, "outline"), "the left sidebar is hidden");
        assert!(
            on_screen(window, "back"),
            "a review shows Back with its left sidebar hidden"
        );
        let back = window.find("back").bounds();
        assert!(
            back.bottom() <= theme_ui::TITLE_BAR_HEIGHT,
            "Back is in the title bar: {back:?}"
        );
        assert!(
            back.left() >= px(70.) && back.left() < px(100.),
            "Back comes right after the traffic lights: {back:?}"
        );
        assert!(
            back.right() <= window.find("toggle-sidebar").bounds().left(),
            "Back comes before the sidebar toggle: {back:?}"
        );
        window.click("back", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, "flaticols/switchfold#482"),
            "Back returns to the pull request list"
        );
        assert!(
            !on_screen(window, "back"),
            "the list has nowhere to go back to"
        );
    })
    .unwrap();
    assert_eq!(cx.update(|cx| workspace.read(cx).reviewing(cx)), None);
}

/// Whether `id` was painted inside the window in the last frame.
fn on_screen(window: &gpui_kit::Window, id: impl Into<gpui_kit::ElementId>) -> bool {
    window.try_find(id).is_some_and(|element| element.visible())
}

fn check_rail_icon() -> gpui_kit::SharedString {
    format!("inspector-check-icon-{}", fixtures::SNAPSHOT_CHECK_ID).into()
}

#[gpui_kit::test]
fn clicking_a_line_number_starts_a_pending_thread(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;
    let (window, _) = open_featured(cx);
    let path = "crates/review/src/thread.rs";
    let threads = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            use app_state_ui::StoresExt as _;
            cx.stores()
                .pull_requests()
                .read(cx)
                .loaded_detail(&featured())
                .map(|detail| {
                    detail
                        .threads
                        .iter()
                        .filter(|thread| thread.path == path && thread.line == 137)
                        .count()
                })
        })
    };
    assert_eq!(threads(cx), Some(0));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("gutter-137-137", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.has_focused_input(cx),
            "the line comment field takes focus"
        );
        window.input("Rename this", cx);
        window.press("enter", cx);
        window.input("and its callers", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        threads(cx),
        Some(0),
        "Enter adds a line instead of submitting"
    );
    cx.update_window(window, |_, window, cx| window.press("cmd-enter", cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(threads(cx), Some(1));
    let body = cx.update(|cx| {
        use app_state_ui::StoresExt as _;
        cx.stores()
            .pull_requests()
            .read(cx)
            .loaded_detail(&featured())
            .and_then(|detail| {
                detail
                    .threads
                    .iter()
                    .find(|thread| thread.line == 137)
                    .map(|thread| thread.comments[0].body.clone())
            })
    });
    assert_eq!(body.as_deref(), Some("Rename this\nand its callers"));
}

/// Picks item `ix` of the context menu open in `window`, once it has come to rest.
fn pick_menu_item(window: AnyWindowHandle, ix: usize, cx: &mut TestAppContext) {
    settle(window, "popup-menu", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.within("popup-menu").click(ix, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn selected_diff_lines_copy_and_quote_into_a_line_comment(cx: &mut TestAppContext) {
    use gpui_kit::{point, px};
    let (window, _) = open_featured(cx);
    // The code starts past each gutter; drag from the first line's indent into the
    // second line's `let`, then open the second line's menu.
    let select_and_open_menu = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let first = window.find("gutter-136-136").bounds();
            let second = window.find("gutter-137-137").bounds();
            let from = point(first.right() + px(12.), first.center().y);
            let to = point(second.right() + px(110.), second.center().y);
            window.drag(from, to, cx);
            window.right_click("gutter-137-137", cx);
        })
        .unwrap();
    };
    select_and_open_menu(cx);
    // Copy, Copy line, separator, Comment on line, Suggest change, Quote in comment.
    pick_menu_item(window, 0, cx);
    let copied = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default();
    assert!(
        copied.contains("pub fn apply_push") && copied.contains("\n        let"),
        "Copy takes the selection across both lines: {copied:?}"
    );
    assert_eq!(copied.lines().count(), 2, "and nothing else: {copied:?}");

    // Picking Copy clicked the menu, which ends the selection as any click does.
    select_and_open_menu(cx);
    pick_menu_item(window, 5, cx);
    cx.update_window(window, |_, window, cx| {
        use gpui_kit::component::WindowExt as _;
        window.render_frame(cx);
        assert!(
            window.has_focused_input(cx),
            "the quote opens a comment on the line, focused"
        );
        window.input("Why both?", cx);
        window.press("cmd-enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let body = cx.update(|cx| {
        use app_state_ui::StoresExt as _;
        cx.stores()
            .pull_requests()
            .read(cx)
            .loaded_detail(&featured())
            .and_then(|detail| {
                detail
                    .threads
                    .iter()
                    .find(|thread| thread.line == 137)
                    .map(|thread| thread.comments[0].body.clone())
            })
    });
    assert_eq!(
        body,
        Some(format!("```rs\n{}\n```\n\nWhy both?", copied.trim_end())),
        "the selection lands as a Rust code block above the comment"
    );
}

/// Answers every agent session with `events` instead of starting an agent, and returns
/// the prompts the sessions were given.
fn script_agent(
    events: impl Fn() -> Vec<acp_client::AgentEvent> + 'static,
    cx: &mut TestAppContext,
) -> std::rc::Rc<std::cell::RefCell<Vec<String>>> {
    let prompts = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = prompts.clone();
    cx.update(|cx| {
        cx.set_global(agent_review_ui::AgentLauncher::new(move |request, _| {
            seen.borrow_mut().push(request.prompt.clone());
            let (sender, receiver) = async_channel::unbounded();
            for event in events() {
                sender.try_send(event).unwrap();
            }
            (receiver, None)
        }))
    });
    prompts
}

#[gpui_kit::test]
fn dragged_lines_ask_an_agent_and_its_suggestion_becomes_a_comment(cx: &mut TestAppContext) {
    use acp_client::{AgentEvent, RunOutcome};
    use gpui_kit::component::WindowExt as _;
    let answer = "**Both are needed.** The loop keeps blocks the reviewer already saw.";
    let suggestion = "Could `entry().or_insert` drop a block whose hunk changed?";
    let prompts = script_agent(
        move || {
            vec![
                AgentEvent::Connected {
                    name: None,
                    version: None,
                },
                AgentEvent::Message("**Both are needed.** ".into()),
                AgentEvent::Message("The loop keeps blocks the reviewer already saw.".into()),
                AgentEvent::Suggestion(suggestion.into()),
                AgentEvent::Finished(RunOutcome::Completed),
            ]
        },
        cx,
    );
    let (window, _) = open_featured(cx);
    let path = "crates/review/src/thread.rs";

    // From the context line above the change, over the removal, into the third added line.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.drag_to("gutter-137-137", "gutter-0-140", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        for line in ["137-137", "138-0", "0-138", "0-139", "0-140"] {
            assert!(
                on_screen(window, format!("selected-{line}")),
                "line {line} is painted as selected"
            );
        }
        for line in ["136-136", "0-141"] {
            assert!(
                !on_screen(window, format!("selected-{line}")),
                "line {line} is outside the drag"
            );
        }
        assert_eq!(
            window.find("ask-agent-heading").label(),
            Some("Ask Claude Code about lines 137\u{2013}140"),
            "the question field names the agent and the lines"
        );
        let heading = window.find("ask-agent-heading").bounds();
        let last = window.find("gutter-0-140").bounds();
        let next = window.find("gutter-0-141").bounds();
        assert!(
            heading.top() >= last.bottom() && heading.bottom() <= next.top(),
            "the field sits under the last selected line: {heading:?}"
        );
        assert!(
            window.has_focused_input(cx),
            "the question field takes focus"
        );
        window.input("Why both passes?", cx);
        window.press("cmd-enter", cx);
    })
    .unwrap();
    cx.run_until_parked();

    let prompt = prompts
        .borrow()
        .first()
        .cloned()
        .expect("the agent was asked");
    assert!(
        prompt.contains(&format!("asks about lines 137\u{2013}140 of `{path}`")),
        "{prompt}"
    );
    assert!(prompt.contains("Why both passes?"), "{prompt}");
    assert!(
        prompt.contains("  138       -        self.blocks = blocks.collect();"),
        "the selection carries its numbers and signs: {prompt}"
    );
    assert!(
        prompt.contains("@@ -201,6 +204,9 @@"),
        "the file's whole change comes along: {prompt}"
    );
    assert!(prompt.contains("`suggest_comment`"), "{prompt}");

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            !on_screen(window, "selected-0-139"),
            "asking ends the selection"
        );
        assert!(
            window.try_find("ask-agent-heading").is_none(),
            "the question field gives way to the answer"
        );
        let shown = window
            .try_find("agent-answer")
            .expect("the answer shows under the selected lines");
        assert!(shown.visible(), "the answer is painted");
        assert_eq!(shown.label(), Some(answer), "both chunks of the reply");
        let suggested = window
            .try_find("suggested-comment")
            .expect("the suggested comment shows under the answer");
        assert!(suggested.visible(), "the suggested comment is painted");
        assert_eq!(suggested.label(), Some(suggestion));
        assert!(
            suggested.bounds().top() >= shown.bounds().bottom(),
            "the suggestion follows the answer"
        );
        window.click("add-suggested-comment", cx);
    })
    .unwrap();
    cx.run_until_parked();

    let pending = cx.update(|cx| {
        use app_state_ui::StoresExt as _;
        cx.stores()
            .pull_requests()
            .read(cx)
            .loaded_detail(&featured())
            .and_then(|detail| {
                detail
                    .threads
                    .iter()
                    .find(|thread| thread.path == path && thread.line == 140)
                    .map(|thread| {
                        (
                            thread.comments[0].body.clone(),
                            thread.comments[0].is_pending,
                        )
                    })
            })
    });
    assert_eq!(
        pending,
        Some((suggestion.to_string(), true)),
        "the suggestion waits in the pending review on the last selected line"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, "suggested-comment-added"),
            "the card says the comment is in the review"
        );
        assert!(
            window.try_find("add-suggested-comment").is_none(),
            "and offers to add it only once"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_click_on_a_line_number_selects_nothing_and_escape_drops_a_selection(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;
    let (window, _) = open_featured(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("gutter-137-137", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            !on_screen(window, "selected-137-137"),
            "a click starts a comment, not a selection"
        );
        assert!(window.try_find("ask-agent-heading").is_none());
        assert!(window.has_focused_input(cx), "the line comment has focus");
        window.drag_to("gutter-136-136", "gutter-137-137", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, "selected-136-136"),
            "the dragged lines are painted as selected"
        );
        assert!(on_screen(window, "ask-agent-heading"));
        // The first Escape leaves the field, the second drops the selection.
        window.press("escape", cx);
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            !on_screen(window, "selected-136-136"),
            "Escape drops the selection"
        );
        assert!(window.try_find("ask-agent-heading").is_none());
        assert!(
            on_screen(window, "gutter-136-136"),
            "and the review stays open"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_split_layout_selects_lines_of_the_side_that_was_dragged(cx: &mut TestAppContext) {
    let (window, _) = open_featured(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(("diff-mode", 1usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.drag_to("split-new-138", "split-new-140", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        for line in ["new-138", "new-139", "new-140"] {
            assert!(
                on_screen(window, format!("selected-{line}")),
                "head line {line} is painted as selected"
            );
        }
        assert!(
            !on_screen(window, "selected-old-138"),
            "the removal beside the first line isn't part of the drag"
        );
        assert_eq!(
            window.find("ask-agent-heading").label(),
            Some("Ask Claude Code about lines 138\u{2013}140")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_drag_released_outside_the_diff_still_ends(cx: &mut TestAppContext) {
    let (window, _) = open_featured(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let from = window.find("gutter-136-136").bounds().center();
        let outside = window.find("toggle-inspector").bounds().center();
        // Let go over the title bar, outside the timeline.
        window.drag(from, outside, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // With the drag over, crossing a line with the button held selects nothing.
        let later = window.find("gutter-0-139").bounds().center();
        window.drag(gpui_kit::point(later.x + px(300.), later.y), later, cx);
        window.render_frame(cx);
        assert!(
            !on_screen(window, "selected-0-139"),
            "a drag that ended outside the diff isn't still extending"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn ask_agent_in_the_line_menu_asks_about_that_line(cx: &mut TestAppContext) {
    let (window, _) = open_featured(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.right_click("gutter-137-137", cx);
    })
    .unwrap();
    // Copy, Copy line, separator, Comment on line, Suggest change, Quote in comment,
    // Ask agent….
    pick_menu_item(window, 6, cx);
    cx.update_window(window, |_, window, cx| {
        use gpui_kit::component::WindowExt as _;
        window.render_frame(cx);
        assert!(
            on_screen(window, "selected-137-137"),
            "the line the menu was opened on is selected"
        );
        assert!(!on_screen(window, "selected-136-136"));
        assert_eq!(
            window.find("ask-agent-heading").label(),
            Some("Ask Claude Code about line 137")
        );
        assert!(window.has_focused_input(cx), "the question field has focus");
    })
    .unwrap();
}

/// Drags over two lines and asks `question` about them.
fn ask_about_two_lines(window: AnyWindowHandle, question: &str, cx: &mut TestAppContext) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.drag_to("gutter-136-136", "gutter-137-137", cx);
        window.render_frame(cx);
        window.input(question, cx);
        window.press("cmd-enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_question_stops_its_suggestion_opens_as_a_draft_and_the_card_dismisses(
    cx: &mut TestAppContext,
) {
    use acp_client::AgentEvent;
    use gpui_kit::component::WindowExt as _;
    // No end of turn: the agent is still at work after suggesting.
    script_agent(
        || {
            vec![
                AgentEvent::Connected {
                    name: None,
                    version: None,
                },
                AgentEvent::Message("Still looking.".into()),
                AgentEvent::Suggestion("Name the pass.".into()),
            ]
        },
        cx,
    );
    let (window, _) = open_featured(cx);
    ask_about_two_lines(window, "Why?", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, "stop-question"),
            "a question in progress offers Stop"
        );
        assert!(window.try_find("dismiss-question").is_none());
        window.click("stop-question", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("stop-question").is_none(),
            "a stopped question no longer offers Stop"
        );
        assert!(on_screen(window, "dismiss-question"));
        assert!(
            on_screen(window, "agent-answer"),
            "what it answered before the stop stays"
        );
        window.click("edit-suggested-comment", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.has_focused_input(cx),
            "Edit opens the suggestion as a line comment draft"
        );
        window.input(" Please.", cx);
        window.press("cmd-enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let body = cx.update(|cx| {
        use app_state_ui::StoresExt as _;
        cx.stores()
            .pull_requests()
            .read(cx)
            .loaded_detail(&featured())
            .and_then(|detail| {
                detail
                    .threads
                    .iter()
                    .find(|thread| thread.line == 137 && thread.comments[0].is_pending)
                    .map(|thread| thread.comments[0].body.clone())
            })
    });
    assert_eq!(
        body.as_deref(),
        Some("Name the pass. Please."),
        "the edited suggestion is the comment"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("dismiss-question", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("agent-answer").is_none(),
            "Dismiss removes the card"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_question_that_fails_says_why(cx: &mut TestAppContext) {
    use acp_client::AgentEvent;
    script_agent(
        || vec![AgentEvent::Failed("The agent isn’t signed in.".into())],
        cx,
    );
    let (window, _) = open_featured(cx);
    ask_about_two_lines(window, "Why?", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let failed = window
            .try_find("agent-question-failed")
            .expect("the failure shows on the card");
        assert!(failed.visible());
        assert_eq!(failed.label(), Some("The agent isn’t signed in."));
        assert!(on_screen(window, "dismiss-question"));
        assert!(window.try_find("suggested-comment").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn quote_reply_on_the_description_quotes_it_in_the_composer(cx: &mut TestAppContext) {
    use app_state_ui::StoresExt as _;
    let (window, _) = open_featured(cx);
    let description = cx.update(|cx| {
        cx.stores()
            .pull_requests()
            .read(cx)
            .loaded_detail(&featured())
            .map(|detail| detail.body.to_string())
            .unwrap_or_default()
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.right_click("description-body", cx);
    })
    .unwrap();
    // Copy, Copy text, separator, Quote reply.
    pick_menu_item(window, 3, cx);
    cx.update_window(window, |_, window, cx| {
        use gpui_kit::component::WindowExt as _;
        window.render_frame(cx);
        assert!(window.has_focused_input(cx), "the composer takes focus");
        window.input("Agreed", cx);
        window.press("cmd-enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let posted = cx.update(|cx| {
        cx.stores()
            .pull_requests()
            .read(cx)
            .loaded_detail(&featured())
            .and_then(|detail| {
                detail.timeline.iter().rev().find_map(|item| match item {
                    TimelineItem::Commented { comment } => Some(comment.body.clone()),
                    _ => None,
                })
            })
            .unwrap_or_default()
    });
    let (quote, reply) = posted
        .rsplit_once("\n\n")
        .expect("the reply follows the quote");
    assert_eq!(reply, "Agreed");
    assert!(
        quote.lines().all(|line| line.starts_with('>')),
        "every line is quoted: {quote:?}"
    );
    let unquoted: Vec<&str> = quote
        .lines()
        .map(|line| line.trim_start_matches('>').trim_start())
        .collect();
    let original: Vec<&str> = description
        .trim_end()
        .lines()
        .map(str::trim_start)
        .collect();
    assert_eq!(
        unquoted, original,
        "with nothing selected the whole description is quoted"
    );
}

#[gpui_kit::test]
fn the_composer_cuts_and_pastes_through_the_app_menu(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;
    let (window, _) = open_featured(cx);
    let open_menu = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.right_click("composer-edit-menu", cx);
        })
        .unwrap();
    };
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("description-reply", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.input("Hello there", cx))
        .unwrap();
    // Cut, Copy, Paste, separator, Select all.
    open_menu(cx);
    pick_menu_item(window, 4, cx);
    open_menu(cx);
    pick_menu_item(window, 0, cx);
    let cut = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(
        cut.as_deref(),
        Some("Hello there"),
        "Cut takes the selected text"
    );

    open_menu(cx);
    pick_menu_item(window, 2, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.has_focused_input(cx), "the composer keeps focus");
        window.press("cmd-enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let posted = cx.update(|cx| {
        use app_state_ui::StoresExt as _;
        cx.stores()
            .pull_requests()
            .read(cx)
            .loaded_detail(&featured())
            .and_then(|detail| {
                detail.timeline.iter().rev().find_map(|item| match item {
                    TimelineItem::Commented { comment } => Some(comment.body.clone()),
                    _ => None,
                })
            })
    });
    assert_eq!(posted.as_deref(), Some("Hello there"), "Paste put it back");
}

#[gpui_kit::test]
fn approve_asks_in_a_popover_listing_approvals(cx: &mut TestAppContext) {
    let (window, _) = open_featured(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("approve", cx);
    })
    .unwrap();
    settle(window, "approve-confirm", cx);
    let viewer_state = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            use app_state_ui::StoresExt as _;
            cx.stores()
                .pull_requests()
                .read(cx)
                .loaded_detail(&featured())
                .and_then(|detail| detail.reviewers.iter().find(|r| r.is_viewer).cloned())
                .map(|viewer| viewer.state)
        })
    };
    assert_eq!(
        viewer_state(cx),
        Some(ReviewerState::Pending),
        "opening the popover approves nothing"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("approve-confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(viewer_state(cx), Some(ReviewerState::Approved));
}

#[gpui_kit::test]
fn menu_actions_close_reopen_approve_and_request_reviews(cx: &mut TestAppContext) {
    use app_state_ui::StoresExt as _;
    let (_, _) = open(cx);
    let key = PullRequestKey::new(RepoSlug::new("flaticols", "switchfold"), 477);
    let state = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            cx.stores()
                .pull_requests()
                .read(cx)
                .pull_request(&key)
                .map(|pr| (pr.state, pr.review))
        })
    };
    let close = cx.update(|cx| {
        cx.stores()
            .pull_requests()
            .clone()
            .update(cx, |store, cx| store.set_open(&key, false, cx))
    });
    cx.run_until_parked();
    assert!(futures::executor::block_on(close).is_ok());
    assert_eq!(
        state(cx).map(|s| s.0),
        Some(pr_model::PullRequestState::Closed)
    );

    let reopen = cx.update(|cx| {
        cx.stores()
            .pull_requests()
            .clone()
            .update(cx, |store, cx| store.set_open(&key, true, cx))
    });
    cx.run_until_parked();
    assert!(futures::executor::block_on(reopen).is_ok());
    assert_eq!(
        state(cx).map(|s| s.0),
        Some(pr_model::PullRequestState::Open)
    );

    let approve = cx.update(|cx| {
        let viewer = cx.stores().settings().read(cx).viewer_actor();
        cx.stores()
            .pull_requests()
            .clone()
            .update(cx, |store, cx| store.approve(&key, &viewer, cx))
    });
    cx.run_until_parked();
    assert!(futures::executor::block_on(approve).is_ok());
    assert_eq!(
        state(cx).map(|s| s.1),
        Some(pr_model::ReviewDecision::Approved)
    );

    let people = cx.update(|cx| {
        cx.stores()
            .pull_requests()
            .clone()
            .update(cx, |store, cx| store.assignable_users(key.repo(), cx))
    });
    cx.run_until_parked();
    let people = futures::executor::block_on(people).expect("reviewers load");
    assert!(people.iter().any(|actor| actor.login == "tanya"));
    let request = cx.update(|cx| {
        let tanya = people.iter().find(|a| a.login == "tanya").cloned().unwrap();
        cx.stores().pull_requests().clone().update(cx, |store, cx| {
            store.request_reviewers(&key, vec![tanya], cx)
        })
    });
    cx.run_until_parked();
    assert!(futures::executor::block_on(request).is_ok());
}

#[gpui_kit::test]
fn picking_a_commit_shows_only_its_changes(cx: &mut TestAppContext) {
    let (window, workspace) = open_featured(cx);
    let review = cx
        .update(|cx| workspace.read(cx).review_view(cx))
        .expect("review open");
    let (all, sha) = cx.update(|cx| {
        let review = review.read(cx);
        let sha = review
            .detail()
            .and_then(|d| d.commits.first())
            .map(|c| c.sha.clone());
        (review.shown_files().len(), sha)
    });
    cx.update_window(window, |_, _, cx| {
        review.update(cx, |review, cx| {
            review.show_commit(sha.clone().unwrap(), cx)
        })
    })
    .unwrap();
    cx.run_until_parked();
    for _ in 0..20 {
        if cx.update(|cx| review.read(cx).shown_files().len()) > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
        cx.run_until_parked();
    }
    let picked = cx.update(|cx| review.read(cx).shown_files().len());
    assert_eq!(picked, all - 1, "the sample commit drops one file");
    cx.update_window(window, |_, _, cx| {
        review.update(cx, |review, cx| review.show_all_commits(cx))
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| review.read(cx).shown_files().len()), all);
}

#[gpui_kit::test]
fn focus_mode_hides_both_sidebars_and_brings_them_back(cx: &mut TestAppContext) {
    let (window, _) = open_featured(cx);
    let shown = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            (
                window.try_find("outline").is_some(),
                window.try_find("inspector").is_some(),
            )
        })
        .unwrap()
    };
    let click = |id: &'static str, cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
        cx.run_until_parked();
    };
    assert_eq!(shown(cx), (true, true));
    click("toggle-inspector", cx);
    assert_eq!(shown(cx), (true, false));
    click("toggle-focus", cx);
    assert_eq!(shown(cx), (false, false));
    click("toggle-focus", cx);
    assert_eq!(shown(cx), (true, false), "focus mode restores what it hid");
    click("toggle-inspector", cx);
    assert_eq!(shown(cx), (true, true));
}

#[gpui_kit::test]
fn a_link_from_zed_opens_a_comment_on_its_line(cx: &mut TestAppContext) {
    use app_state_ui::StoresExt as _;
    let (window, workspace) = open(cx);
    cx.update(|cx| {
        let store = cx.stores().pull_requests().clone();
        store.update(cx, |store, cx| store.load_detail(&featured(), cx));
    });
    cx.run_until_parked();
    let (path, line) = cx.update(|cx| {
        let store = cx.stores().pull_requests().read(cx);
        let detail = store.loaded_detail(&featured()).unwrap();
        let file = detail.files.iter().find(|f| !f.hunks.is_empty()).unwrap();
        let line = file
            .hunks
            .iter()
            .flat_map(|h| &h.lines)
            .find_map(|l| l.new_line)
            .unwrap();
        (file.path.clone(), line)
    });
    let url = zed_bridge::SwitchfoldLink::Open {
        key: featured(),
        file: Some(path),
        line: Some(line),
    }
    .to_url();
    cx.update_window(window, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_link(&url, window, cx))
    })
    .unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    let composer = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("line-comment-cancel").is_some()
        })
        .unwrap();
    assert!(composer, "the link opens a comment composer on that line");
}

#[gpui_kit::test]
fn zed_agent_drafts_pending_comments_but_cannot_post(cx: &mut TestAppContext) {
    use app_state_ui::StoresExt as _;
    use zed_bridge::mcp::{BridgeRequest, tool};
    let (window, workspace) = open_featured(cx);
    let ask = |request: BridgeRequest, cx: &mut TestAppContext| {
        let task = cx
            .update_window(window, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.answer_zed(request, window, cx)
                })
            })
            .unwrap();
        cx.run_until_parked();
        cx.foreground_executor().block_test(task)
    };
    let threads = ask(BridgeRequest::new(tool::THREADS, serde_json::json!({})), cx);
    assert!(!threads.is_error && threads.text.contains("thread_id"));

    let (path, line) = cx.update(|cx| {
        let store = cx.stores().pull_requests().read(cx);
        let detail = store.loaded_detail(&featured()).unwrap();
        let file = detail.files.iter().find(|f| !f.hunks.is_empty()).unwrap();
        let line = file
            .hunks
            .iter()
            .flat_map(|h| &h.lines)
            .find_map(|l| l.new_line)
            .unwrap();
        (file.path.clone(), line)
    });
    let drafted = ask(
        BridgeRequest::new(
            tool::COMMENT,
            serde_json::json!({ "path": path, "line": line, "body": "From Zed" }),
        ),
        cx,
    );
    assert!(!drafted.is_error, "{}", drafted.text);
    let outside = ask(
        BridgeRequest::new(
            tool::COMMENT,
            serde_json::json!({ "path": path, "line": 999_999, "body": "Nope" }),
        ),
        cx,
    );
    assert!(outside.is_error);
    let pending = cx.update(|cx| {
        cx.stores()
            .pull_requests()
            .read(cx)
            .loaded_detail(&featured())
            .unwrap()
            .threads
            .iter()
            .flat_map(|t| &t.comments)
            .any(|c| c.is_pending && c.body == "From Zed")
    });
    assert!(pending, "the comment waits in the pending review");
    let other = ask(
        BridgeRequest::new("submit_review", serde_json::json!({})),
        cx,
    );
    assert!(other.is_error);
}

#[gpui_kit::test]
fn list_filters_show_as_chips_that_clear_them(cx: &mut TestAppContext) {
    let (window, workspace) = open(cx);
    let list = cx.update(|cx| workspace.read(cx).pull_request_list().clone());
    list.update(cx, |list, cx| {
        list.update_filters(|filters| filters.author = Some("tanya".into()), cx)
    });
    cx.run_until_parked();
    let chip = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("chip-Author").is_some()
        })
        .unwrap();
    assert!(chip, "an active filter is visible above the list");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("chip-Author", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        list.read_with(cx, |list, _| list.filters().author.clone()),
        None
    );
    let gone = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("chip-Author").is_none()
        })
        .unwrap();
    assert!(gone);
}

/// Right-clicks `row` and returns the painted label of each item in its menu, by index.
fn row_menu_labels(
    window: AnyWindowHandle,
    row: &'static str,
    cx: &mut TestAppContext,
) -> Vec<Option<String>> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.right_click(row, cx);
    })
    .unwrap();
    settle(window, "popup-menu", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let menu = window.within("popup-menu");
        (0..40usize)
            .map(|ix| {
                menu.try_find(ix)
                    .and_then(|item| item.label().map(str::to_string))
            })
            .collect()
    })
    .unwrap()
}

fn menu_index(labels: &[Option<String>], label: &str) -> Option<usize> {
    labels
        .iter()
        .position(|item| item.as_deref() == Some(label))
}

fn merge_queue(cx: &mut TestAppContext) -> Vec<String> {
    use app_state_ui::StoresExt as _;
    cx.update(|cx| {
        cx.stores()
            .settings()
            .read(cx)
            .preferences()
            .merge_queue
            .clone()
    })
}

#[gpui_kit::test]
fn dragging_across_the_title_bar_filter_selects_text_instead_of_moving_the_window(
    cx: &mut TestAppContext,
) {
    use gpui_kit::point;
    let (window, _) = open(cx);
    cx.update_window(window, |_, window, cx| {
        window.click("filter-edit-menu", cx);
        window.input("switchfold", cx);
        let field = window.find("filter-edit-menu").bounds();
        // The test window panics if anything asks it to move, as the title bar does
        // when a press it owns turns into a drag.
        // From the empty space after the text to before its first letter.
        window.drag(
            field.center(),
            point(field.left() + px(4.), field.center().y),
            cx,
        );
        window.press("backspace", cx);
        assert!(
            window
                .within("filter-edit-menu")
                .try_find("clean")
                .is_none(),
            "the drag selected all the filter text, so backspace emptied the field"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn merge_queue_menu_adds_and_removes(cx: &mut TestAppContext) {
    let (window, _) = open(cx);
    let row = "flaticols/switchfold#482";
    let labels = row_menu_labels(window, row, cx);
    let add = menu_index(&labels, "Add to merge queue").expect("the menu offers to queue it");
    pick_menu_item(window, add, cx);
    assert_eq!(merge_queue(cx), [featured().id()]);

    let labels = row_menu_labels(window, row, cx);
    assert_eq!(
        menu_index(&labels, "Add to merge queue"),
        None,
        "a queued pull request isn't offered to be queued again"
    );
    let remove = menu_index(&labels, "Remove from merge queue")
        .expect("a queued pull request offers removal");
    pick_menu_item(window, remove, cx);
    assert!(merge_queue(cx).is_empty());
}

fn queue_featured_pair(cx: &mut TestAppContext) {
    use app_state_ui::StoresExt as _;
    let second = PullRequestKey::new(RepoSlug::new("flaticols", "switchfold"), 479);
    cx.update(|cx| {
        let settings = cx.stores().settings().clone();
        settings.update(cx, |settings, cx| {
            settings.update_preferences(cx, |p| {
                p.set_queued(&featured().id(), true);
                p.set_queued(&second.id(), true);
            })
        });
    });
    cx.run_until_parked();
}

/// Sidebar rows are named section-item-child; the merge queue is section 1, and its
/// first repository holds the queued pull requests.
const FIRST_QUEUED: &str = "1-0-0";

/// The painted name and state of each queued switchfold row, top to bottom.
fn merge_queue_rows(window: AnyWindowHandle, cx: &mut TestAppContext) -> Vec<String> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let mut rows: Vec<(gpui_kit::Pixels, String)> = [482, 479]
            .into_iter()
            .filter_map(|number| {
                let row = window.try_find(format!("merge-queue-flaticols/switchfold#{number}"))?;
                let label = row.label()?.to_string();
                row.visible().then(|| (row.bounds().top(), label))
            })
            .collect();
        rows.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        rows.into_iter().map(|(_, label)| label).collect()
    })
    .unwrap()
}

#[gpui_kit::test]
fn merge_queue_section_lists_rows_in_order(cx: &mut TestAppContext) {
    let (window, _) = open(cx);
    assert!(
        merge_queue_rows(window, cx).is_empty(),
        "no merge queue rows until something is queued"
    );
    queue_featured_pair(cx);
    assert_eq!(
        merge_queue_rows(window, cx),
        [
            "Render review thread as a single scroll with inline diffs · Queued",
            "ACP: stream agent findings as draft comments · Queued"
        ],
        "queued pull requests show by title, in queue order"
    );
    let state_width = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window
                .find("merge-queue-flaticols/switchfold#482")
                .bounds()
                .size
                .width
        })
        .unwrap();
    assert!(
        state_width <= gpui_kit::px(20.),
        "the state is an icon, leaving the row's width to the title, not {state_width:?} of text"
    );
}

#[gpui_kit::test]
fn list_rows_set_the_repository_name_apart(cx: &mut TestAppContext) {
    let (window, _) = open(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let repo = window.find("repo:flaticols/switchfold#482");
        assert!(
            repo.visible(),
            "the repository name is its own painted element"
        );
        assert_eq!(repo.label(), Some("switchfold"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn merge_queue_tells_when_it_skips_a_pull_request(cx: &mut TestAppContext) {
    let (window, _) = open(cx);
    // The sample has no merge data for #479 or #121, so the queue can't find them.
    for row in ["flaticols/switchfold#479", "flaticols/gathering-app#121"] {
        let labels = row_menu_labels(window, row, cx);
        let add = menu_index(&labels, "Add to merge queue").expect("the menu offers to queue it");
        pick_menu_item(window, add, cx);
    }
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window
                .find("merge-queue-notice-flaticols/switchfold#479")
                .label(),
            Some("#479 skipped: not found"),
            "a skip shows as a notification, and a later one doesn't replace it"
        );
        assert_eq!(
            window
                .find("merge-queue-notice-flaticols/gathering-app#121")
                .label(),
            Some("#121 skipped: not found")
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn merge_queue_move_down_reorders_rows(cx: &mut TestAppContext) {
    let (window, _) = open(cx);
    queue_featured_pair(cx);
    let labels = row_menu_labels(window, FIRST_QUEUED, cx);
    let down = menu_index(&labels, "Move down").expect("a queued row offers Move down");
    pick_menu_item(window, down, cx);
    // Moving starts a tick, so the states after " · " depend on the sample's merge data.
    let titles: Vec<String> = merge_queue_rows(window, cx)
        .into_iter()
        .map(|row| row.split(" · ").next().unwrap_or_default().to_string())
        .collect();
    assert_eq!(
        titles,
        [
            "ACP: stream agent findings as draft comments",
            "Render review thread as a single scroll with inline diffs"
        ],
        "Move down swaps the row with the next one"
    );
}

#[gpui_kit::test]
fn pinned_repositories_get_a_section_that_folds(cx: &mut TestAppContext) {
    use app_state_ui::StoresExt as _;
    let (window, _) = open(cx);
    let find = |id: &'static str, cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
        .unwrap()
    };
    assert!(
        !find("fold-Pinned", cx),
        "no Pinned section until something is pinned"
    );
    cx.update(|cx| {
        let settings = cx.stores().settings().clone();
        settings.update(cx, |settings, cx| {
            settings.update_preferences(cx, |p| {
                p.set_pinned("flaticols/switchfold", true);
                p.set_repository_color(
                    "flaticols/switchfold",
                    Some(settings_model::RepositoryColor::Blue),
                );
            })
        });
    });
    cx.run_until_parked();
    assert!(find("fold-Pinned", cx));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("fold-Pinned", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let folded = cx.update(|cx| {
        cx.stores()
            .settings()
            .read(cx)
            .preferences()
            .is_folded("Pinned")
    });
    assert!(folded, "the chevron folds the section and remembers it");
    assert!(find("fold-Repositories", cx), "Repositories folds too");
}

#[gpui_kit::test]
fn a_color_circle_sets_the_repository_color_and_closes_the_menu(cx: &mut TestAppContext) {
    use app_state_ui::StoresExt as _;
    let (window, _) = open(cx);
    cx.update(|cx| {
        let settings = cx.stores().settings().clone();
        settings.update(cx, |settings, cx| {
            settings.update_preferences(cx, |p| p.set_pinned("flaticols/switchfold", true))
        });
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // Sidebar rows are named section-row; section 1 is Pinned.
        window.right_click("1-0", cx);
    })
    .unwrap();
    settle(window, "repo-color-Red", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("repo-color-Red", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let color = cx.update(|cx| {
        cx.stores()
            .settings()
            .read(cx)
            .preferences()
            .repository_color("flaticols/switchfold")
    });
    assert_eq!(color, Some(settings_model::RepositoryColor::Red));
    let still_open = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find("repo-color-Red").is_some()
        })
        .unwrap();
    assert!(!still_open, "picking a color closes the menu");
}

#[gpui_kit::test]
fn merging_from_the_title_bar_uses_the_chosen_method(cx: &mut TestAppContext) {
    use app_state_ui::StoresExt as _;
    let (window, _) = open_featured(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("merge", cx);
    })
    .unwrap();
    settle(window, "merge-confirm", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("merge-confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let state = cx.update(|cx| {
        cx.stores()
            .pull_requests()
            .read(cx)
            .pull_request(&featured())
            .map(|pr| pr.state)
    });
    assert_eq!(
        state,
        Some(pr_model::PullRequestState::Merged),
        "merging with the repository's default, squash, marks it merged"
    );
}

#[gpui_kit::test]
fn agents_run_read_only_commands_unasked_once_the_setting_allows_it(cx: &mut TestAppContext) {
    use acp_client::{AgentEvent, Decision, PermissionChoice, PermissionPrompt};
    use app_state_ui::StoresExt as _;
    type Answer = futures::channel::oneshot::Receiver<Option<String>>;
    let answers: std::rc::Rc<std::cell::RefCell<Vec<Answer>>> = Default::default();
    let kept = answers.clone();
    script_agent(
        move || {
            let prompt = |command: &str| {
                let (prompt, answer) = PermissionPrompt::scripted(
                    format!("Run {command}"),
                    Some(command.to_string()),
                    vec![
                        PermissionChoice::new("allow", "Allow", Decision::AllowOnce),
                        PermissionChoice::new("deny", "Deny", Decision::Deny),
                    ],
                );
                kept.borrow_mut().push(answer);
                AgentEvent::Permission(prompt)
            };
            vec![
                AgentEvent::Connected {
                    name: None,
                    version: None,
                },
                prompt("sed -n 120,160p crates/review/src/thread.rs | grep -n blocks"),
                AgentEvent::Message("Read the loop.".into()),
                prompt("rm crates/review/src/thread.rs"),
            ]
        },
        cx,
    );
    let (window, _) = open(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("cmd-,", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // Settings navigation rows are section-group-row; Agents & editor is the third.
        window.click("0-0-2", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("allow-read-only-commands").checked(),
            Some(false),
            "agents ask before every command by default"
        );
        window.click("allow-read-only-commands", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("allow-read-only-commands").checked(),
            Some(true),
            "the switch turns on"
        );
        window.click("back-to-pull-requests", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let allowed = cx.update(|cx| {
        cx.stores()
            .settings()
            .read(cx)
            .preferences()
            .allow_read_only_commands
    });
    assert!(allowed, "the setting is saved");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("flaticols/switchfold#482", cx);
    })
    .unwrap();
    cx.run_until_parked();

    ask_about_two_lines(window, "Why both?", cx);
    let mut answers = answers.borrow_mut();
    assert_eq!(answers.len(), 2);
    assert_eq!(
        answers[0].try_recv(),
        Ok(Some(Some("allow".to_string()))),
        "a command that only reads runs without asking"
    );
    assert_eq!(
        answers[1].try_recv(),
        Ok(None),
        "rm still waits for the reviewer"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, "allow-once"),
            "rm still asks in the question card"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn agents_read_and_search_files_unasked_once_the_setting_allows_it(cx: &mut TestAppContext) {
    use acp_client::{AgentEvent, Decision, PermissionChoice, PermissionPrompt, ToolKind};
    use app_state_ui::StoresExt as _;
    type Answer = futures::channel::oneshot::Receiver<Option<String>>;
    let answers: std::rc::Rc<std::cell::RefCell<Vec<Answer>>> = Default::default();
    let kept = answers.clone();
    script_agent(
        move || {
            let prompt = |title: &str, command: Option<&str>, kind: ToolKind| {
                let (prompt, answer) = PermissionPrompt::scripted(
                    title,
                    command.map(str::to_string),
                    vec![
                        PermissionChoice::new("allow", "Allow", Decision::AllowOnce),
                        PermissionChoice::new("deny", "Deny", Decision::Deny),
                    ],
                );
                kept.borrow_mut().push(answer);
                AgentEvent::Permission(prompt.with_kind(kind))
            };
            vec![
                AgentEvent::Connected {
                    name: None,
                    version: None,
                },
                prompt("Read ../shared/config.rs", None, ToolKind::Read),
                prompt("Search for apply_push", None, ToolKind::Search),
                prompt("Fetch https://example.com", None, ToolKind::Fetch),
                prompt(
                    "Read it",
                    Some("rm crates/review/src/thread.rs"),
                    ToolKind::Read,
                ),
            ]
        },
        cx,
    );
    let (window, _) = open(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("cmd-,", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("0-0-2", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("allow-read-tools").checked(),
            Some(false),
            "agents ask before reading outside the worktree by default"
        );
        window.click("allow-read-tools", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("allow-read-tools").checked(),
            Some(true),
            "the read tools switch turns on"
        );
        window.click("back-to-pull-requests", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        cx.update(|cx| cx
            .stores()
            .settings()
            .read(cx)
            .preferences()
            .allow_read_tools),
        "the read tools setting is saved"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("flaticols/switchfold#482", cx);
    })
    .unwrap();
    cx.run_until_parked();

    ask_about_two_lines(window, "Why both?", cx);
    let mut answers = answers.borrow_mut();
    assert_eq!(answers.len(), 4);
    assert_eq!(
        answers[0].try_recv(),
        Ok(Some(Some("allow".to_string()))),
        "a read tool runs without asking"
    );
    assert_eq!(
        answers[1].try_recv(),
        Ok(Some(Some("allow".to_string()))),
        "a search tool runs without asking"
    );
    // The card holds one prompt; the next one replaces the fetch, which then counts as
    // unanswered rather than allowed.
    assert!(
        !matches!(answers[2].try_recv(), Ok(Some(Some(_)))),
        "fetching from the web is not allowed without the reviewer"
    );
    assert_eq!(
        answers[3].try_recv(),
        Ok(None),
        "a command labelled as a read is judged as a command and asks"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, "allow-once"),
            "the command asks in the question card"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_reviewer_replies_to_an_agent_in_the_same_session(cx: &mut TestAppContext) {
    use acp_client::{AgentEvent, RunControl, RunOutcome};
    let (agent, events) = async_channel::unbounded::<AgentEvent>();
    let (control, follow_ups) = RunControl::scripted();
    let launch = std::cell::RefCell::new(Some((events, control)));
    cx.update(|cx| {
        cx.set_global(agent_review_ui::AgentLauncher::new(move |_, _| {
            let (events, control) = launch.borrow_mut().take().expect("one review starts");
            (events, Some(control))
        }))
    });
    for event in [
        AgentEvent::Connected {
            name: None,
            version: None,
        },
        AgentEvent::Message("One finding in `hunk.rs`.".into()),
        AgentEvent::TurnEnded(RunOutcome::Completed),
    ] {
        agent.try_send(event).unwrap();
    }
    let (window, _) = open_featured(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("cmd-shift-a", cx);
    })
    .unwrap();
    settle(window, "start-review", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("start-review", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let id = cx.update(|cx| {
        agent_review_ui::active_runs(&featured(), cx)
            .first()
            .expect("the run waits for a reply")
            .entity_id()
            .as_u64()
    });
    let input = format!("agent-reply-input-{id}");
    let send = format!("send-agent-reply-{id}");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, input.clone()),
            "a finished turn offers a reply to the agent"
        );
        window.click(input.clone(), cx);
        window.input("Is line 31 safe?", cx);
        window.press("cmd-enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        follow_ups.try_recv().as_deref(),
        Ok("Is line 31 safe?"),
        "the reply goes to the same session"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            !on_screen(window, send.clone()),
            "no reply while the agent answers"
        );
    })
    .unwrap();

    for event in [
        AgentEvent::Message("Yes, the guard covers it.".into()),
        AgentEvent::TurnEnded(RunOutcome::Completed),
    ] {
        agent.try_send(event).unwrap();
    }
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, send.clone()),
            "the answer ends a turn, so another reply is possible"
        );
        window.click(
            gpui_kit::ElementId::NamedInteger("timeline-filter".into(), 0),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    // The run's card sits at the end of the thread, below everything else.
    for _ in 0..6 {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.scroll(
                "timeline",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-4000.))),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
        let shown = cx
            .update_window(window, |_, window, cx| {
                window.render_frame(cx);
                on_screen(window, send.clone())
            })
            .unwrap();
        if shown {
            break;
        }
    }
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, send.clone()),
            "the thread keeps the run's card, with its reply, while the agent waits"
        );
        window.click(format!("dismiss-run-{id}"), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        follow_ups.is_closed(),
        "dismissing the run ends the agent's session"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!on_screen(window, send.clone()), "the run is gone");
    })
    .unwrap();
}

/// Agent sessions a test holds open: each request and the sender of its events.
type HeldSessions = std::rc::Rc<
    std::cell::RefCell<
        Vec<(
            acp_client::ReviewRequest,
            async_channel::Sender<acp_client::AgentEvent>,
        )>,
    >,
>;

/// Starts every agent session with an open channel and keeps its sender, so the test
/// moves each run along by hand.
fn hold_agent_sessions(cx: &mut TestAppContext) -> HeldSessions {
    let sessions: std::rc::Rc<std::cell::RefCell<Vec<_>>> = Default::default();
    let kept = sessions.clone();
    cx.update(|cx| {
        cx.set_global(agent_review_ui::AgentLauncher::new(move |request, _| {
            let (sender, receiver) = async_channel::unbounded();
            sender
                .try_send(acp_client::AgentEvent::Connected {
                    name: None,
                    version: None,
                })
                .unwrap();
            kept.borrow_mut().push((request, sender));
            (receiver, None)
        }))
    });
    sessions
}

fn start_agent_review(window: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("cmd-shift-a", cx);
    })
    .unwrap();
    settle(window, "start-review", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("start-review", cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn plan(done: usize, total: usize) -> acp_client::AgentEvent {
    acp_client::AgentEvent::Plan(
        (0..total)
            .map(|ix| {
                acp_client::PlanStep::new(
                    format!("Step {ix}"),
                    if ix < done {
                        acp_client::PlanStatus::Completed
                    } else {
                        acp_client::PlanStatus::InProgress
                    },
                )
            })
            .collect(),
    )
}

#[gpui_kit::test]
fn reviews_of_two_pull_requests_run_at_once_with_their_progress_in_the_bell(
    cx: &mut TestAppContext,
) {
    let sessions = hold_agent_sessions(cx);
    let (window, workspace) = open_featured(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("reviews-running").is_none(),
            "no count on the bell before any review"
        );
    })
    .unwrap();
    start_agent_review(window, cx);
    let second = PullRequestKey::new(RepoSlug::new("flaticols", "switchfold"), 479);
    cx.update_window(window, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_pull_request(second.clone(), window, cx)
        });
    })
    .unwrap();
    cx.run_until_parked();
    start_agent_review(window, cx);
    assert_eq!(sessions.borrow().len(), 2, "both reviews started");
    let progress_width = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find("reviews-progress").bounds().size.width
        })
        .unwrap()
    };
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("reviews-running").label(),
            Some("2"),
            "the bell counts both running reviews"
        );
    })
    .unwrap();
    // A run whose prompt carries the diff counts every file as seen; a shared plan
    // measures it by its steps instead.
    for (_, session) in sessions.borrow().iter() {
        session.try_send(plan(0, 2)).unwrap();
    }
    cx.run_until_parked();
    let before = progress_width(cx);

    // A test frame paints whether or not anything asked for one, so count the
    // workspace's notifications too: without them the real window keeps a stale bell.
    let notified = std::rc::Rc::new(std::cell::Cell::new(0));
    let counter = notified.clone();
    let _watch = cx.update(|cx| cx.observe(&workspace, move |_, _| counter.set(counter.get() + 1)));
    sessions.borrow()[0].1.try_send(plan(1, 2)).unwrap();
    cx.run_until_parked();
    assert!(
        notified.get() > 0,
        "a review moving on another pull request asks the title bar to repaint"
    );
    let halfway = progress_width(cx);
    assert!(
        halfway > before,
        "the bell's bar grows as a review on another pull request moves ({before:?} → {halfway:?})"
    );

    sessions.borrow()[1]
        .1
        .try_send(acp_client::AgentEvent::Finished(
            acp_client::RunOutcome::Completed,
        ))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("reviews-running").label(),
            Some("1"),
            "a finished review leaves the count"
        );
        window.click("notifications", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let open = cx.update(|cx| {
        workspace
            .read(cx)
            .review_view(cx)
            .map(|view| view.read(cx).key().clone())
    });
    assert_eq!(
        open,
        Some(second),
        "the newest review is listed first and opens"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, "reviews-start-agent"),
            "it opens on the Reviews tab"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn codex_offers_model_and_effort_once_signed_in_with_chatgpt(cx: &mut TestAppContext) {
    use app_state_ui::StoresExt as _;
    let sessions = hold_agent_sessions(cx);
    let (window, workspace) = open(cx);
    cx.update(|cx| {
        cx.stores()
            .settings()
            .clone()
            .update(cx, |settings, cx| settings.make_default_agent("codex", cx))
    });
    cx.update_window(window, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_pull_request(featured(), window, cx)
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("cmd-shift-a", cx);
    })
    .unwrap();
    settle(window, "start-review", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window
                .try_find("start-form-sign-in-chatgpt")
                .and_then(|button| button.label().map(|label| label.to_string())),
            Some("Continue with ChatGPT".to_string()),
            "Codex offers ChatGPT before offering models"
        );
        assert!(window.try_find("start-form-chatgpt-plan").is_none());
        window.click("start-form-sign-in-chatgpt", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("ok").is_some(),
            "the first sign-in opens the ChatGPT plan welcome"
        );
    })
    .unwrap();
    settle(window, "ok", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("ok").label(),
            Some("Got it"),
            "the first sign-in says the plan is in use"
        );
        window.click("ok", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("start-form-chatgpt-plan").label(),
            Some("Using ChatGPT plan"),
            "signed in, the form says the review spends the plan"
        );
        assert!(on_screen(window, "start-form-manage-usage"));
        assert!(
            !on_screen(window, "start-form-sign-in-chatgpt"),
            "the sign-in gives way to the pickers"
        );
        window.click("start-review", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let request = sessions
        .borrow()
        .first()
        .map(|(request, _)| request.clone())
        .expect("the review started");
    assert_eq!(
        (
            request.choices.model.as_deref(),
            request.choices.effort.as_deref()
        ),
        (Some("gpt-6.2-sol"), Some("low")),
        "the account's first model and its first effort go to the agent"
    );
    let env: std::collections::HashMap<_, _> = request.env.iter().cloned().collect();
    assert_eq!(
        env.get("ACCESS_TOKEN").map(String::as_str),
        Some("sample-access-token"),
        "Codex gets the ChatGPT plan's token"
    );
    let config = env
        .get("CODEX_HOME")
        .and_then(|home| {
            std::fs::read_to_string(std::path::Path::new(home).join("config.toml")).ok()
        })
        .unwrap_or_default();
    assert!(
        config.contains(r#"model_provider = "openai_chatgpt_plan""#)
            && config.contains(r#"env_key = "ACCESS_TOKEN""#),
        "Codex reads Switchfold's plan configuration, not the CLI's: {config}"
    );
}

#[gpui_kit::test]
fn settings_continue_with_chatgpt_and_sign_out_again(cx: &mut TestAppContext) {
    let (window, _) = open(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("cmd-,", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(on_screen(window, "sign-in-chatgpt"), "signed out at first");
        window.click("sign-in-chatgpt", cx);
    })
    .unwrap();
    cx.run_until_parked();
    settle(window, "ok", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("ok", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("chatgpt-account").label(),
            Some("reviewer@example.com"),
            "the signed-in ChatGPT account shows"
        );
        assert_eq!(
            window.find("chatgpt-plan-use").label(),
            Some("Using ChatGPT plan for Codex reviews"),
            "it says reviews spend the plan"
        );
        assert!(on_screen(window, "chatgpt-manage-usage"));
        assert!(!on_screen(window, "sign-in-chatgpt"));
        window.click("chatgpt-sign-out", cx);
    })
    .unwrap();
    cx.run_until_parked();
    settle(window, "ok", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("ok", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, "sign-in-chatgpt"),
            "signing out offers Continue with ChatGPT again"
        );
        assert!(window.try_find("chatgpt-account").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_review_stopped_by_the_plan_limit_offers_manage_usage(cx: &mut TestAppContext) {
    let sessions = hold_agent_sessions(cx);
    let (window, _) = open_featured(cx);
    start_agent_review(window, cx);
    sessions.borrow()[0]
        .1
        .try_send(acp_client::AgentEvent::Failed(
            "subscription_sharing_usage_limit_exceeded: Usage limit reached".into(),
        ))
        .unwrap();
    cx.run_until_parked();
    let id = cx.update(|cx| {
        agent_review_ui::all_runs(cx)
            .first()
            .expect("the run is listed")
            .entity_id()
            .as_u64()
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, format!("manage-usage-{id}")),
            "a plan limit sends the reviewer to ChatGPT's usage settings"
        );
        assert!(on_screen(window, format!("review-again-{id}")));
    })
    .unwrap();
}

/// Runs git in `dir`, panicking with its message on failure.
fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// A clone named `switchfold` under a fresh `dir`, whose origin has the featured pull
/// request's head branch.
fn clone_with_featured_branch(dir: &std::path::Path) -> std::path::PathBuf {
    std::fs::remove_dir_all(dir).ok();
    let origin = dir.join("origin");
    std::fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "--quiet", "-b", "main"]);
    git(&origin, &["config", "user.email", "t@example.com"]);
    git(&origin, &["config", "user.name", "t"]);
    std::fs::write(origin.join("a.txt"), "base\n").unwrap();
    git(&origin, &["add", "."]);
    git(&origin, &["commit", "--quiet", "-m", "base"]);
    git(&origin, &["checkout", "--quiet", "-b", "feat/thread-view"]);
    std::fs::write(origin.join("a.txt"), "thread view\n").unwrap();
    git(&origin, &["commit", "--quiet", "-am", "thread view"]);
    git(&origin, &["checkout", "--quiet", "main"]);
    let clone = dir.join("switchfold");
    git(
        dir,
        &["clone", "--quiet", &origin.to_string_lossy(), "switchfold"],
    );
    clone
}

#[gpui_kit::test]
fn the_row_menu_checks_a_pull_request_out_in_a_new_worktree(cx: &mut TestAppContext) {
    use app_state_ui::StoresExt as _;
    use gpui_kit::component::WindowExt as _;
    let dir = std::env::temp_dir().join(format!("switchfold-ui-worktree-{}", std::process::id()));
    let clone = clone_with_featured_branch(&dir);
    let (window, _) = open(cx);
    cx.update(|cx| {
        let settings = cx.stores().settings().clone();
        settings.update(cx, |settings, cx| {
            settings.set_repository_path("flaticols/switchfold", clone.clone(), cx)
        });
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.right_click("flaticols/switchfold#482", cx);
    })
    .unwrap();
    // Open on GitHub, Open in Zed, Diff in Zed, Check out, Check out in new worktree.
    pick_menu_item(window, 4, cx);
    settle(window, "new-worktree-create", cx);
    let default = dir.join("switchfold.feat-thread-view");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("new-worktree-branch").label(),
            Some("Branch feat/thread-view")
        );
        assert_eq!(
            window.find("new-worktree-destination").label(),
            Some(format!("Creates {}", default.display()).as_str()),
            "the folder defaults to <clone>.<branch> beside the clone"
        );
    })
    .unwrap();

    let chosen = dir.join("review-482");
    cx.update_window(window, |_, window, cx| {
        assert!(window.has_focused_input(cx), "the folder field takes focus");
        window.press("cmd-a", cx);
        window.input(&chosen.to_string_lossy(), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("new-worktree-destination").label(),
            Some(format!("Creates {}", chosen.display()).as_str()),
            "the typed folder replaces the default"
        );
        window.click("new-worktree-create", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            !on_screen(window, "new-worktree-create"),
            "creating closes the dialog"
        );
    })
    .unwrap();
    assert_eq!(
        git(&chosen, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "feat/thread-view"
    );
    assert_eq!(
        std::fs::read_to_string(chosen.join("a.txt")).unwrap(),
        "thread view\n"
    );
    assert!(!default.exists());
    assert_eq!(git(&clone, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui_kit::test]
fn the_sort_menu_groups_the_list_by_milestone(cx: &mut TestAppContext) {
    use app_state_ui::StoresExt as _;
    let (window, workspace) = open(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            !on_screen(window, "milestone:v0.9"),
            "the list starts ungrouped"
        );
        window.click("list-sort", cx);
    })
    .unwrap();
    // Recently updated, Least recently updated, Most commented, a separator, Group by milestone.
    pick_menu_item(window, 4, cx);
    assert!(
        cx.update(|cx| {
            cx.stores()
                .settings()
                .read(cx)
                .preferences()
                .group_pull_requests_by_milestone
        }),
        "the menu item turns the preference on"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, "milestone:v0.9"),
            "a milestone header is painted above its pull requests"
        );
        assert_eq!(window.find("milestone:v0.9").label(), Some("v0.9"));
        assert_eq!(window.find("milestone:v1.0").label(), Some("v1.0"));
        assert_eq!(window.find("no-milestone").label(), Some("No milestone"));
        let top = |id: &'static str| window.find(id).bounds().top();
        let painted = [
            "milestone:v0.9",
            "flaticols/switchfold#482",
            "flaticols/switchfold#477",
            "milestone:v1.0",
            "flaticols/gathering-app#121",
            "flaticols/switchfold#470",
            "no-milestone",
            "flaticols/gathering-app#118",
        ];
        for pair in painted.windows(2) {
            assert!(
                top(pair[0]) < top(pair[1]),
                "{} is painted above {}",
                pair[0],
                pair[1]
            );
        }
        assert_eq!(
            top("flaticols/gathering-app#121") - top("milestone:v1.0"),
            window.rem_size() * 2.375,
            "a row starts right under its milestone header"
        );
    })
    .unwrap();

    // v1.0's first row is the fourth pull request on screen; ungrouped, #477 is.
    cx.update_window(window, |_, window, cx| {
        for _ in 0..4 {
            window.press("down", cx);
        }
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| workspace.read(cx).reviewing(cx)),
        Some(PullRequestKey::new(
            RepoSlug::new("flaticols", "gathering-app"),
            121
        )),
        "the keyboard walks the rows in the grouped order"
    );

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("list-sort", cx);
    })
    .unwrap();
    pick_menu_item(window, 4, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            !on_screen(window, "milestone:v0.9"),
            "picking the item again removes the headers"
        );
        assert!(
            window.find("flaticols/gathering-app#121").bounds().top()
                < window.find("flaticols/switchfold#477").bounds().top(),
            "the rows return to the sort's order"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_keyboard_keeps_its_row_on_screen_in_a_long_list(cx: &mut TestAppContext) {
    let (window, workspace) = open(cx);
    // Opens the selected row to learn which it is, returns, and checks the list still
    // shows it whole.
    let assert_selection_shows = |cx: &mut TestAppContext, message: &str| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();
        let selected = cx
            .update(|cx| workspace.read(cx).reviewing(cx))
            .expect("the selected row opens");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let list = window.find("pull-request-rows").bounds();
            let row = window
                .try_find(selected.id())
                .unwrap_or_else(|| panic!("{message}: {selected:?} is not painted"))
                .bounds();
            assert!(
                row.top() >= list.top() && row.bottom() <= list.bottom(),
                "{message}: {selected:?} at {row:?} is outside the list at {list:?}"
            );
        })
        .unwrap();
        selected
    };

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // Sidebar rows are named section-row; All open is the fifth inbox.
        window.click("0-4", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        for _ in 0..25 {
            window.press("down", cx);
        }
    })
    .unwrap();
    cx.run_until_parked();
    let ungrouped = assert_selection_shows(cx, "the list scrolls to the selected row");

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("list-sort", cx);
    })
    .unwrap();
    pick_menu_item(window, 4, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        for _ in 0..6 {
            window.press("down", cx);
        }
    })
    .unwrap();
    cx.run_until_parked();
    let grouped = assert_selection_shows(cx, "the grouped list scrolls to the selected row");
    assert_ne!(ungrouped, grouped, "the selection moved on");
}

fn switchfold_pr(number: u64) -> PullRequestKey {
    PullRequestKey::new(RepoSlug::new("flaticols", "switchfold"), number)
}

#[gpui_kit::test]
fn a_stack_shows_in_the_list_and_walks_from_the_inspector(cx: &mut TestAppContext) {
    let (window, workspace) = open(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, "stack:flaticols/switchfold#482"),
            "a stacked row paints its stack marker"
        );
        for (number, label) in [(470, "Stack 2/4"), (477, "Stack 3/4"), (482, "Stack 4/4")] {
            let row = window
                .find(format!("flaticols/switchfold#{number}"))
                .bounds();
            let marker = window.find(format!("stack:flaticols/switchfold#{number}"));
            assert_eq!(marker.label(), Some(label));
            assert!(
                row.contains(&marker.bounds().center()),
                "#{number}'s marker sits inside its row"
            );
        }
        assert!(
            window.try_find("stack:flaticols/switchfold#479").is_none(),
            "a pull request outside a stack has no marker"
        );
        window.click("flaticols/switchfold#470", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| workspace.read(cx).reviewing(cx)),
        Some(switchfold_pr(470))
    );

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, "stack-entry-flaticols/switchfold#477"),
            "the inspector lists the stack's pull requests"
        );
        let entry = |number: u64| window.find(format!("stack-entry-flaticols/switchfold#{number}"));
        assert_eq!(
            entry(470).label(),
            Some("#470 Fix hunk expansion off-by-one at end of file, this pull request"),
            "the open pull request is marked in its stack"
        );
        assert_eq!(
            entry(477).label(),
            Some("#477 Map GitHub repositories to local worktrees")
        );
        assert_eq!(
            entry(468).label(),
            Some("#468 Split hunk rendering out of the diff view"),
            "a merged member the list doesn't hold is still listed"
        );
        for pair in [468, 470, 477, 482].windows(2) {
            assert!(
                entry(pair[0]).bounds().top() < entry(pair[1]).bounds().top(),
                "#{} is painted above #{}: the stack reads in merge order",
                pair[0],
                pair[1]
            );
        }
        let inspector = window.find("inspector").bounds();
        assert!(
            inspector.contains(&entry(482).bounds().center()),
            "the stack sits in the inspector"
        );
        window.click("stack-entry-flaticols/switchfold#482", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| workspace.read(cx).reviewing(cx)),
        Some(featured()),
        "clicking another entry opens that pull request"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("stack-entry-flaticols/switchfold#482").label(),
            Some(
                "#482 Render review thread as a single scroll with inline diffs, this pull request"
            ),
            "the mark moves to the pull request that opened"
        );
        assert_eq!(
            window.find("stack-entry-flaticols/switchfold#470").label(),
            Some("#470 Fix hunk expansion off-by-one at end of file")
        );
        window.click("stack-entry-flaticols/switchfold#468", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| workspace.read(cx).reviewing(cx)),
        Some(switchfold_pr(468)),
        "a member outside the list opens too"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("stack-entry-flaticols/switchfold#468").label(),
            Some("#468 Split hunk rendering out of the diff view, this pull request"),
            "its review loads and shows the stack"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_queued_pull_request_says_so_in_the_list_and_the_merge_popover(cx: &mut TestAppContext) {
    use app_state_ui::StoresExt as _;
    let queued = PullRequestKey::new(RepoSlug::new("flaticols", "gathering-app"), 118);
    let (window, workspace) = open(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, "merge-queue:flaticols/gathering-app#118"),
            "a queued row paints its merge queue marker"
        );
        assert_eq!(
            window
                .find("merge-queue:flaticols/gathering-app#118")
                .label(),
            Some("In merge queue")
        );
        assert!(
            window
                .try_find("merge-queue:flaticols/switchfold#482")
                .is_none(),
            "a pull request outside the queue has no marker"
        );
        window.click("flaticols/gathering-app#118", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| workspace.read(cx).reviewing(cx)),
        Some(queued.clone())
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("merge").label(),
            Some("Queued"),
            "the title bar's Merge button says the pull request is queued"
        );
        window.click("merge", cx);
    })
    .unwrap();
    settle(window, "merge-confirm", cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("merge-status").label(),
            Some("In the merge queue, waiting for its checks."),
            "the merge popover reports the queue"
        );
        window.click("merge-confirm", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| {
            cx.stores()
                .pull_requests()
                .read(cx)
                .pull_request(&queued)
                .map(|pr| pr.state)
        }),
        Some(pr_model::PullRequestState::Open),
        "the queue merges it, so Merge is off"
    );
}

#[gpui_kit::test]
fn the_sort_menu_groups_the_list_by_stack(cx: &mut TestAppContext) {
    use app_state_ui::StoresExt as _;
    const STACK: &str = "stack-group:flaticols/switchfold#12";
    let preferences = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let preferences = cx.stores().settings().read(cx).preferences();
            (
                preferences.group_pull_requests_by_stack,
                preferences.group_pull_requests_by_milestone,
            )
        })
    };
    let (window, workspace) = open(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!on_screen(window, STACK), "the list starts ungrouped");
        window.click("list-sort", cx);
    })
    .unwrap();
    // Three orders, a separator, Group by milestone, Group by stack.
    pick_menu_item(window, 5, cx);
    assert_eq!(
        preferences(cx),
        (true, false),
        "the menu item turns the preference on"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, STACK),
            "a stack header is painted above its pull requests"
        );
        assert_eq!(
            window.find(STACK).label(),
            Some("Stack #12 · switchfold, 3 of 4"),
            "the header says the list holds three of the stack's four"
        );
        assert_eq!(window.find("no-stack").label(), Some("Not in a stack"));
        let top = |id: &'static str| window.find(id).bounds().top();
        let painted = [
            STACK,
            "flaticols/switchfold#470",
            "flaticols/switchfold#477",
            "flaticols/switchfold#482",
            "no-stack",
            "flaticols/switchfold#479",
            "flaticols/gathering-app#121",
        ];
        for pair in painted.windows(2) {
            assert!(
                top(pair[0]) < top(pair[1]),
                "{} is painted above {}",
                pair[0],
                pair[1]
            );
        }
        window.press("down", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| workspace.read(cx).reviewing(cx)),
        Some(switchfold_pr(470)),
        "the keyboard starts at the stack's first pull request, not the sort's"
    );

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("list-sort", cx);
    })
    .unwrap();
    pick_menu_item(window, 4, cx);
    assert_eq!(
        preferences(cx),
        (false, true),
        "grouping by milestone replaces grouping by stack"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            !on_screen(window, STACK) && on_screen(window, "milestone:v0.9"),
            "milestone headers take the stack headers' place"
        );
        window.click("list-sort", cx);
    })
    .unwrap();
    pick_menu_item(window, 5, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("list-sort", cx);
    })
    .unwrap();
    pick_menu_item(window, 5, cx);
    assert_eq!(
        preferences(cx),
        (false, false),
        "picking the checked grouping ungroups the list"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            !on_screen(window, STACK) && !on_screen(window, "no-stack"),
            "the headers go"
        );
        assert!(
            window.find("flaticols/switchfold#482").bounds().top()
                < window.find("flaticols/switchfold#470").bounds().top(),
            "the rows return to the sort's order"
        );
    })
    .unwrap();
}

/// Turns the wheel by `delta` with the pointer just inside the code of the line whose
/// gutter is `gutter`.
fn wheel_over_code(
    window: &mut gpui_kit::Window,
    gutter: &'static str,
    delta: gpui_kit::Point<gpui_kit::Pixels>,
    cx: &mut gpui_kit::App,
) {
    use gpui_kit::InputEvent as _;
    let gutter = window.find(gutter).bounds();
    let position = gpui_kit::point(gutter.right() + px(24.), gutter.center().y);
    window.dispatch_event(
        gpui_kit::MouseMoveEvent {
            position,
            ..Default::default()
        }
        .to_platform_input(),
        cx,
    );
    window.dispatch_event(
        gpui_kit::ScrollWheelEvent {
            position,
            delta: gpui_kit::ScrollDelta::Pixels(delta),
            ..Default::default()
        }
        .to_platform_input(),
        cx,
    );
    window.render_frame(cx);
}

#[gpui_kit::test]
fn long_diff_lines_scroll_sideways_with_the_rest_of_their_file(cx: &mut TestAppContext) {
    use gpui_kit::point;
    let (window, _) = open_featured(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let edge = window.find("timeline").bounds().right();
        let long = window.find("code-0-139").bounds();
        let short = window.find("code-0-140").bounds();
        let gutter = window.find("gutter-0-139").bounds();
        assert!(
            long.right() > edge,
            "the sample's long line runs past the card: {long:?} in {edge:?}"
        );

        wheel_over_code(window, "gutter-0-140", point(px(-200.), px(0.)), cx);
        assert_eq!(
            window.find("code-0-140").bounds().left(),
            short.left() - px(200.),
            "the wheel moves the code of the line it is over"
        );
        assert_eq!(
            window.find("code-0-139").bounds().left(),
            long.left() - px(200.),
            "and the file's other lines move with it"
        );
        assert_eq!(
            window.find("gutter-0-139").bounds(),
            gutter,
            "line numbers stay where they are"
        );

        wheel_over_code(window, "gutter-0-140", point(px(-9000.), px(0.)), cx);
        let scrolled = window.find("code-0-139").bounds();
        assert!(
            scrolled.right() < edge,
            "scrolling all the way brings the long line's end into the card: {scrolled:?}"
        );
        assert_eq!(
            window.find("code-0-140").bounds().left(),
            scrolled.left(),
            "a short line stops where the long one does"
        );

        wheel_over_code(window, "gutter-0-140", point(px(0.), px(-60.)), cx);
        assert_eq!(
            window.find("gutter-0-139").bounds().top(),
            gutter.top() - px(60.),
            "a vertical wheel over code still scrolls the timeline"
        );
        assert_eq!(
            window.find("code-0-139").bounds().left(),
            scrolled.left(),
            "and leaves the code where it was sideways"
        );

        use gpui_kit::component::WindowExt as _;
        window.click("gutter-137-137", cx);
        window.render_frame(cx);
        assert!(
            window.has_focused_input(cx),
            "line numbers still start a comment with code scrolled under them"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_open_review_rewraps_when_the_setting_changes(cx: &mut TestAppContext) {
    use gpui_kit::point;
    let (window, _) = open_featured(cx);
    let set_wrap = |wrap: bool, cx: &mut TestAppContext| {
        cx.update(|cx| {
            use app_state_ui::StoresExt as _;
            cx.stores().settings().clone().update(cx, |settings, cx| {
                settings.update_preferences(cx, |p| p.wrap_diff_lines = wrap)
            });
        });
        cx.run_until_parked();
    };
    let one_line = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find("gutter-0-139").bounds().size.height
        })
        .unwrap();

    set_wrap(true, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let long = window.find("gutter-0-139").bounds();
        assert!(
            long.size.height >= one_line * 2.,
            "the long line's row grows in the review that is open: {long:?}"
        );
        assert_eq!(
            window.find("gutter-0-140").bounds().top(),
            long.bottom(),
            "and the list makes room for it instead of drawing the next line over it"
        );
    })
    .unwrap();

    set_wrap(false, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let long = window.find("gutter-0-139").bounds();
        assert_eq!(long.size.height, one_line, "turning it off unwraps the row");
        assert_eq!(
            window.find("gutter-0-140").bounds().top(),
            long.bottom(),
            "and the list closes the gap"
        );
        let code = window.find("code-0-139").bounds().left();
        wheel_over_code(window, "gutter-0-140", point(px(-200.), px(0.)), cx);
        assert_eq!(
            window.find("code-0-139").bounds().left(),
            code - px(200.),
            "and the code scrolls sideways again"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_wrap_switch_wraps_long_diff_lines(cx: &mut TestAppContext) {
    use gpui_kit::point;
    let (window, _) = open(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("cmd-,", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // Settings navigation rows are section-group-row; Appearance is the sixth.
        window.click("0-0-5", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("wrap-diff-lines").checked(),
            Some(false),
            "long lines scroll by default"
        );
        window.click("wrap-diff-lines", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("wrap-diff-lines").checked(),
            Some(true),
            "the switch turns on"
        );
        window.click("back-to-pull-requests", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("flaticols/switchfold#482", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let edge = window.find("timeline").bounds().right();
        let long = window.find("code-0-139").bounds();
        let one_line = window.find("gutter-0-140").bounds().size.height;
        assert!(
            long.right() < edge,
            "the long line fits the card: {long:?} in {edge:?}"
        );
        assert!(
            long.size.height >= one_line * 2.,
            "by taking more rows of text: {long:?}, one line is {one_line:?}"
        );
        assert_eq!(
            window.find("gutter-0-139").bounds().size.height,
            long.size.height,
            "its gutter grows with it"
        );
        assert_eq!(
            window.find("gutter-0-141").bounds().top(),
            window.find("gutter-0-140").bounds().bottom(),
            "and the lines below follow without a gap"
        );

        wheel_over_code(window, "gutter-0-139", point(px(-200.), px(0.)), cx);
        assert_eq!(
            window.find("code-0-139").bounds().left(),
            long.left(),
            "wrapped code has nowhere to scroll sideways"
        );
    })
    .unwrap();
}

/// Sends `event` as the platform would.
fn send(window: &mut gpui_kit::Window, event: impl gpui_kit::InputEvent, cx: &mut gpui_kit::App) {
    window.dispatch_event(event.to_platform_input(), cx);
}

/// Rests the pointer on `position`, where a trackpad gesture then happens.
fn point_at(
    window: &mut gpui_kit::Window,
    position: gpui_kit::Point<gpui_kit::Pixels>,
    cx: &mut gpui_kit::App,
) {
    send(
        window,
        gpui_kit::MouseMoveEvent {
            position,
            ..Default::default()
        },
        cx,
    );
}

/// One pinch gesture over the featured row: it starts, then reports each of `deltas`.
fn pinch(window: AnyWindowHandle, deltas: &[f32], cx: &mut TestAppContext) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let position = window.find("flaticols/switchfold#482").bounds().center();
        point_at(window, position, cx);
        let event = |delta, phase| gpui_kit::PinchEvent {
            position,
            delta,
            phase,
            ..Default::default()
        };
        send(window, event(0., gpui_kit::TouchPhase::Started), cx);
        for delta in deltas {
            send(window, event(*delta, gpui_kit::TouchPhase::Moved), cx);
        }
    })
    .unwrap();
    cx.run_until_parked();
}

fn featured_row_height(window: AnyWindowHandle, cx: &mut TestAppContext) -> gpui_kit::Pixels {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.find("flaticols/switchfold#482").bounds().size.height
    })
    .unwrap()
}

#[gpui_kit::test]
fn a_pinch_steps_the_interface_size_with_a_haptic_tick(cx: &mut TestAppContext) {
    use haptics_ui::Haptic;
    let (window, _) = open(cx);
    let played = cx.update(haptics_ui::record);
    let normal = featured_row_height(window, cx);

    pinch(window, &[0.1], cx);
    assert_eq!(
        featured_row_height(window, cx),
        normal,
        "a slight pinch leaves the size alone"
    );
    assert!(played.borrow().is_empty(), "and plays nothing");

    pinch(window, &[0.15, 0.15], cx);
    let larger = featured_row_height(window, cx);
    assert!(
        larger > normal,
        "spreading the fingers draws the list larger: {larger:?} after {normal:?}"
    );
    assert_eq!(
        played.borrow().as_slice(),
        [Haptic::LevelChange],
        "with one tick for the one size it moved"
    );

    pinch(window, &[0.3, 0.3, 0.3, 0.3], cx);
    let largest = featured_row_height(window, cx);
    assert!(largest > larger, "a longer pinch goes on: {largest:?}");
    assert_eq!(
        played.borrow().len(),
        2,
        "the largest size is one step further, and pinching past it plays nothing"
    );

    pinch(window, &[-0.3], cx);
    assert_eq!(
        featured_row_height(window, cx),
        larger,
        "closing the fingers steps back at once, whatever was pinched past the limit"
    );
    assert_eq!(played.borrow().len(), 3);
}

/// A stand-in for the `zed` launcher that appends its arguments to the returned file.
fn recording_zed(dir: &std::path::Path) -> (String, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt as _;
    let script = dir.join("zed");
    let opened = dir.join("opened");
    std::fs::write(
        &script,
        format!("#!/bin/sh\necho \"$@\" >> '{}'\n", opened.display()),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (script.to_string_lossy().into_owned(), opened)
}

/// Presses the code of the line whose gutter is `gutter` through the trackpad's stages:
/// a click, harder into the force stage and holding there, then letting go.
fn force_click_code(window: AnyWindowHandle, gutter: &'static str, cx: &mut TestAppContext) {
    use gpui_kit::{MouseButton, PressureStage};
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let gutter = window.find(gutter).bounds();
        let position = gpui_kit::point(gutter.right() + px(24.), gutter.center().y);
        let pressure = |stage, pressure| gpui_kit::MousePressureEvent {
            position,
            stage,
            pressure,
            ..Default::default()
        };
        point_at(window, position, cx);
        send(
            window,
            gpui_kit::MouseDownEvent {
                position,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            },
            cx,
        );
        send(window, pressure(PressureStage::Normal, 0.6), cx);
        send(window, pressure(PressureStage::Force, 0.1), cx);
        send(window, pressure(PressureStage::Force, 0.5), cx);
        send(window, pressure(PressureStage::Force, 0.2), cx);
        send(window, pressure(PressureStage::Normal, 0.4), cx);
        send(
            window,
            gpui_kit::MouseUpEvent {
                position,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            },
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_force_click_on_a_line_opens_it_in_zed_once(cx: &mut TestAppContext) {
    use app_state_ui::StoresExt as _;
    use gpui_kit::component::WindowExt as _;
    let dir = std::env::temp_dir().join(format!("switchfold-ui-force-{}", std::process::id()));
    let clone = clone_with_featured_branch(&dir);
    let (zed, opened) = recording_zed(&dir);
    let (window, _) = open_featured(cx);
    cx.update(|cx| {
        let settings = cx.stores().settings().clone();
        settings.update(cx, |settings, cx| {
            settings.set_repository_path("flaticols/switchfold", clone.clone(), cx);
            settings.update_preferences(cx, |preferences| {
                preferences.zed_command = zed;
                preferences.open_files_at = settings_model::OpenFilesAt::WorkingTree;
            });
        });
    });
    cx.run_until_parked();

    force_click_code(window, "gutter-137-137", cx);
    let lines = |opened: &std::path::Path| -> Vec<String> {
        std::fs::read_to_string(opened)
            .unwrap_or_default()
            .lines()
            // Settings asks a newly set launcher for its version.
            .filter(|line| *line != "--version")
            .map(str::to_string)
            .collect()
    };
    let first = lines(&opened);
    assert_eq!(
        first.len(),
        1,
        "one press opens Zed once, however long it is held: {first:?}"
    );
    assert!(
        first[0].starts_with(&format!("{} {}/", clone.display(), clone.display()))
            && first[0].ends_with(":137"),
        "at the pressed line of the file, inside the clone: {first:?}"
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            !on_screen(window, "selected-137-137"),
            "the press selects no line"
        );
        assert!(!window.has_focused_input(cx), "and starts no comment on it");
        assert!(on_screen(window, "gutter-137-137"), "the review stays open");
    })
    .unwrap();

    force_click_code(window, "gutter-136-136", cx);
    let second = lines(&opened);
    assert_eq!(second.len(), 2, "the next press opens again: {second:?}");
    assert!(second[1].ends_with(":136"), "{second:?}");
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui_kit::test]
fn a_swipe_back_leaves_the_review_for_the_list(cx: &mut TestAppContext) {
    use gpui_kit::{MouseButton, NavigationDirection};
    let (window, workspace) = open_featured(cx);
    let swipe = |direction, cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let position = window.bounds().size.center();
            point_at(window, position, cx);
            send(
                window,
                gpui_kit::MouseDownEvent {
                    position,
                    button: MouseButton::Navigate(direction),
                    click_count: 1,
                    ..Default::default()
                },
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
    };

    swipe(NavigationDirection::Forward, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            on_screen(window, "gutter-137-137"),
            "there is nowhere forward to go: the review stays"
        );
    })
    .unwrap();

    swipe(NavigationDirection::Back, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("gutter-137-137").is_none(),
            "a swipe back takes the diff off screen"
        );
        assert!(
            on_screen(window, "flaticols/switchfold#482"),
            "and brings the list back"
        );
    })
    .unwrap();
    assert_eq!(cx.update(|cx| workspace.read(cx).reviewing(cx)), None);
}

#[gpui_kit::test]
fn the_keyboard_page_lists_the_trackpad_gestures(cx: &mut TestAppContext) {
    let (window, _) = open(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("cmd-,", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // Settings navigation rows are section-group-row; Keyboard is the seventh.
        window.click("0-0-6", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // The section is the page's last, below the fold: wheel down to it.
        let position = window.bounds().size.center();
        point_at(window, position, cx);
        send(
            window,
            gpui_kit::ScrollWheelEvent {
                position,
                delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-2000.))),
                ..Default::default()
            },
            cx,
        );
        window.render_frame(cx);
        for id in ["trackpad-pinch", "trackpad-force-click", "trackpad-swipe"] {
            assert!(on_screen(window, id), "{id} is on the Keyboard page");
        }
    })
    .unwrap();
}
