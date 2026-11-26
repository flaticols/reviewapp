use std::rc::Rc;

use app_state_ui::actions::{GoBack, ToggleInspector, ToggleSidebar};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, TitleBar,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use gpui_kit::{
    AnyElement, App, ClickEvent, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, TitlebarOptions, Window, WindowOptions, div, prelude::FluentBuilder as _,
    px, relative, size,
};
use theme_ui::TypographyExt as _;
use widgets_ui::InitialsAvatar;

/// Window options for a Switchfold window: the title bar draws itself, and the
/// traffic lights sit centered in it.
pub fn window_options(cx: &App) -> WindowOptions {
    let base = TitleBar::window_options();
    let bounds = gpui_kit::Bounds::centered(None, size(px(1440.), px(900.)), cx);
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Switchfold".into()),
            traffic_light_position: Some(theme_ui::TRAFFIC_LIGHT_POSITION),
            ..TitleBar::title_bar_options()
        }),
        window_bounds: Some(gpui_kit::WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(960.), px(600.))),
        ..base
    }
}

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// The title bar: Back on screens opened from a list, sidebar toggle, the current
/// repository, the current screen's actions, the signed-in account and, on screens with a
/// right sidebar, its toggle.
#[derive(IntoElement)]
pub struct AppTitleBar {
    location: SharedString,
    back: Option<(SharedString, ClickHandler)>,
    show_sidebar_toggle: bool,
    sidebar_open: bool,
    inspector_open: Option<bool>,
    show_account: bool,
    viewer_name: Option<SharedString>,
    title: Option<AnyElement>,
    actions: Option<AnyElement>,
    on_notifications: Option<ClickHandler>,
    reviews: Option<ReviewProgress>,
}

/// Agent reviews at work, for the notifications button.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReviewProgress {
    /// How many reviews are running.
    pub running: usize,
    /// How far they are together, from 0 to 1.
    pub fraction: f32,
}

impl AppTitleBar {
    /// A title bar naming `location`, such as `flaticols / switchfold`.
    pub fn new(location: impl Into<SharedString>) -> Self {
        Self {
            location: location.into(),
            back: None,
            show_sidebar_toggle: true,
            sidebar_open: false,
            inspector_open: None,
            show_account: true,
            viewer_name: None,
            title: None,
            actions: None,
            on_notifications: None,
            reviews: None,
        }
    }

    /// Shows how many agent reviews are running, and how far along, on the
    /// notifications button.
    pub fn reviews(mut self, progress: ReviewProgress) -> Self {
        self.reviews = Some(progress).filter(|progress| progress.running > 0);
        self
    }

    /// Shows Back as the bar's first item, after the traffic lights. `list` names where it
    /// returns to, such as `Review requests`.
    pub fn on_back(
        mut self,
        list: impl Into<SharedString>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.back = Some((list.into(), Rc::new(handler)));
        self
    }

    /// Hides notifications and the account, for screens shown before signing in.
    pub fn without_account(mut self) -> Self {
        self.show_account = false;
        self
    }

    /// Hides the sidebar toggle, for screens without a sidebar.
    pub fn without_sidebar_toggle(mut self) -> Self {
        self.show_sidebar_toggle = false;
        self
    }

    /// Marks the sidebar toggle as on while the sidebar is showing.
    pub fn sidebar_open(mut self, open: bool) -> Self {
        self.sidebar_open = open;
        self
    }

    /// Shows the right sidebar's toggle as the bar's last item, marked on while `open`.
    /// Screens without a right sidebar leave it out.
    pub fn inspector_open(mut self, open: bool) -> Self {
        self.inspector_open = Some(open);
        self
    }

    /// Shows the signed-in account's avatar.
    pub fn viewer(mut self, name: impl Into<SharedString>) -> Self {
        self.viewer_name = Some(name.into());
        self
    }

    /// Shows `title` in place of the location, such as the pull request under review.
    pub fn title(mut self, title: impl IntoElement) -> Self {
        self.title = Some(title.into_any_element());
        self
    }

    /// Shows the current screen's actions, such as Approve, before notifications.
    pub fn actions(mut self, actions: impl IntoElement) -> Self {
        self.actions = Some(actions.into_any_element());
        self
    }

    /// Handles the notifications button.
    pub fn on_notifications(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_notifications = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for AppTitleBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let leading = h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .when_some(self.back, |this, (list, handler)| {
                this.child(
                    Button::new("back")
                        .ghost()
                        .small()
                        .icon(IconName::ArrowLeft)
                        .tooltip_with_action(format!("Back to {list}"), &GoBack, None)
                        .on_click(move |event, window, cx| handler(event, window, cx)),
                )
            })
            .when(self.show_sidebar_toggle, |this| {
                this.child(
                    Button::new("toggle-sidebar")
                        .ghost()
                        .small()
                        .icon(
                            Icon::new(IconName::PanelLeft).text_color(if self.sidebar_open {
                                cx.theme().foreground
                            } else {
                                cx.theme().muted_foreground
                            }),
                        )
                        .tooltip_with_action(
                            if self.sidebar_open {
                                "Hide the sidebar"
                            } else {
                                "Show the sidebar"
                            },
                            &ToggleSidebar,
                            None,
                        )
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(ToggleSidebar), cx)
                        }),
                )
            })
            .child(match self.title {
                Some(title) => title,
                None => h_flex()
                    .min_w_0()
                    .gap_1p5()
                    .text_ui()
                    .text_color(cx.theme().muted_foreground)
                    .child(Icon::new(IconName::FolderGit2).small())
                    .child(div().min_w_0().truncate().child(self.location))
                    .into_any_element(),
            });

        // No-wrap keeps the actions' min-content width honest; otherwise button labels
        // count as wrappable and the actions overflow off the right edge.
        let trailing = h_flex()
            .flex_shrink_0()
            .whitespace_nowrap()
            .justify_end()
            .gap_2()
            .pr_3()
            // Presses on the actions stay theirs: otherwise TitleBar sees them too, so a
            // double click in the filter zooms the window and a drag across it moves it.
            .when_some(self.actions, |this, actions| {
                this.child(
                    div()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(actions),
                )
            })
            .when(self.show_account, |this| {
                let reviews = self.reviews;
                let tooltip: SharedString = match reviews {
                    Some(ReviewProgress {
                        running: 1,
                        fraction,
                    }) => format!("1 agent review running · {:.0}%", fraction * 100.).into(),
                    Some(ReviewProgress { running, fraction }) => {
                        format!("{running} agent reviews running · {:.0}%", fraction * 100.).into()
                    }
                    None => "Notifications".into(),
                };
                let bell = Button::new("notifications")
                    .ghost()
                    .small()
                    .icon(IconName::Bell)
                    .tooltip(tooltip)
                    .when_some(self.on_notifications, |this, handler| {
                        this.on_click(move |event, window, cx| handler(event, window, cx))
                    });
                // The count and the bar have no handlers of their own, so a click on
                // them still reaches the bell.
                this.child(
                    div()
                        .relative()
                        .child(bell)
                        .when_some(reviews, |this, reviews| {
                            this.child(
                                div()
                                    .id("reviews-running")
                                    .aria_label(SharedString::from(reviews.running.to_string()))
                                    .test_support()
                                    .absolute()
                                    .top(px(-3.))
                                    .right(px(-5.))
                                    .min_w(px(14.))
                                    .h(px(14.))
                                    .px(px(3.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .bg(cx.theme().primary)
                                    .text_color(cx.theme().primary_foreground)
                                    .text_size(px(9.))
                                    .child(SharedString::from(reviews.running.to_string())),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .bottom(px(1.))
                                    .left(px(5.))
                                    .right(px(5.))
                                    .h(px(2.))
                                    .rounded_full()
                                    .bg(cx.theme().muted)
                                    .child(
                                        div()
                                            .id("reviews-progress")
                                            .test_support()
                                            .h_full()
                                            .rounded_full()
                                            .bg(cx.theme().primary)
                                            .w(relative(reviews.fraction.clamp(0., 1.))),
                                    ),
                            )
                        }),
                )
            })
            .when_some(
                self.viewer_name.filter(|_| self.show_account),
                |this, name| this.child(InitialsAvatar::new(&name)),
            )
            .when_some(self.inspector_open, |this, open| {
                this.child(
                    Button::new("toggle-inspector")
                        .ghost()
                        .small()
                        .icon(Icon::new(IconName::PanelRight).text_color(if open {
                            cx.theme().foreground
                        } else {
                            cx.theme().muted_foreground
                        }))
                        .tooltip_with_action(
                            if open {
                                "Hide the right sidebar"
                            } else {
                                "Show the right sidebar"
                            },
                            &ToggleInspector,
                            None,
                        )
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(ToggleInspector), cx)
                        }),
                )
            });

        TitleBar::new()
            .h(theme_ui::TITLE_BAR_HEIGHT)
            .bg(cx.theme().title_bar)
            // TitleBar's bar never shrinks below its content's intrinsic width, which
            // counts the full title. Absolute layout keeps the row out of that sum so a
            // long title truncates instead of pushing the actions off the window.
            .child(
                div().relative().flex_1().h_full().child(
                    h_flex()
                        .absolute()
                        .inset_0()
                        .gap_4()
                        .child(leading)
                        .child(trailing),
                ),
            )
    }
}
