//! Settings › Accounts: the GitHub accounts Switchfold loads pull requests with.

use app_state_ui::ChatGptState;
use app_state_ui::StoresExt as _;
use github_auth_ui::{TokenForm, TokenFormEvent};
use gpui_kit::assets::IconName;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{
    Icon, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariant, ButtonVariants as _},
    dialog::DialogButtonProps,
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
};
use gpui_kit::{
    AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window, div,
};
use settings_model::{Account, AccountSource};
use widgets_ui::{
    AvatarSize, InitialsAvatar, SettingsPage, SettingsRow, SettingsSection, StatusTag, Tone,
};

/// The Accounts page. Owns the token form while it is open.
pub struct AccountsPage {
    token_form: Option<Entity<TokenForm>>,
    _subscriptions: Vec<Subscription>,
}

impl AccountsPage {
    /// Creates the page.
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = cx.stores().settings().clone();
        let chatgpt = cx.stores().chatgpt().clone();
        chatgpt.update(cx, |chatgpt, cx| chatgpt.refresh(cx));
        Self {
            token_form: None,
            _subscriptions: vec![
                cx.observe(&settings, |_, _, cx| cx.notify()),
                cx.observe(&chatgpt, |_, _, cx| cx.notify()),
            ],
        }
    }

    /// Opens the Add personal access token form.
    pub fn show_token_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.token_form.is_some() {
            return;
        }
        let form = cx.new(|cx| TokenForm::new(window, cx));
        self._subscriptions
            .push(cx.subscribe(&form, |this, _, event: &TokenFormEvent, cx| {
                if *event == TokenFormEvent::Done {
                    this.token_form = None;
                    cx.notify();
                }
            }));
        self.token_form = Some(form);
        cx.notify();
    }

    fn render_account(
        &self,
        account: &Account,
        is_default: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = format!("{}@{}", account.login, account.host);
        let login = account.login.clone();
        let host = account.host.clone();
        let mut row = SettingsRow::with_title_element(
            div()
                .font_weight(FontWeight::MEDIUM)
                .child(SharedString::from(account.login.clone())),
        )
        .leading(InitialsAvatar::new(account.display_name()).size(AvatarSize::Large))
        .description(account.description());
        if is_default {
            row = row.trailing(StatusTag::new(Tone::Neutral, "Default").icon(IconName::Check));
        }
        if account.is_expiring_soon() {
            row = row.trailing(StatusTag::new(Tone::Warning, "Expires soon").icon(IconName::Clock));
        }
        let primary = match account.source {
            AccountSource::Token { .. } if account.is_expiring_soon() => {
                let view = cx.entity();
                Button::new(SharedString::from(format!("renew-{id}")))
                    .outline()
                    .small()
                    .label("Renew…")
                    .on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| this.show_token_form(window, cx))
                    })
            }
            _ => {
                let (login, host) = (login.clone(), host.clone());
                Button::new(SharedString::from(format!("sign-out-{id}")))
                    .outline()
                    .small()
                    .label("Sign out")
                    .on_click(move |_, window, cx| {
                        confirm_sign_out(login.clone(), host.clone(), window, cx)
                    })
            }
        };
        row.trailing(primary).trailing(
            Button::new(SharedString::from(format!("account-more-{id}")))
                .ghost()
                .small()
                .icon(IconName::Ellipsis)
                .accessibility_label("More account actions")
                .dropdown_menu_with_anchor(
                    gpui_kit::Anchor::TopRight,
                    move |menu: PopupMenu, _, _| {
                        let (default_login, default_host) = (login.clone(), host.clone());
                        let (sign_out_login, sign_out_host) = (login.clone(), host.clone());
                        menu.item(
                            PopupMenuItem::new("Make default")
                                .disabled(is_default)
                                .on_click(move |_, _, cx| {
                                    let (login, host) =
                                        (default_login.clone(), default_host.clone());
                                    cx.stores().settings().clone().update(cx, |settings, cx| {
                                        settings.make_default_account(&login, &host, cx)
                                    });
                                }),
                        )
                        .separator()
                        .item(
                            PopupMenuItem::new("Sign out…")
                                .icon(Icon::new(IconName::LogOut))
                                .on_click(move |_, window, cx| {
                                    confirm_sign_out(
                                        sign_out_login.clone(),
                                        sign_out_host.clone(),
                                        window,
                                        cx,
                                    )
                                }),
                        )
                    },
                ),
        )
    }
}

/// Where ChatGPT's usage page is, from OpenAI's Sign in with ChatGPT guidelines.
const CHATGPT_USAGE_URL: &str = "https://chatgpt.com/settings/usage";

/// The ChatGPT section: sign in so Codex reviews spend the plan, then the account, its
/// plan use and a link to its usage.
fn chatgpt_section(cx: &gpui_kit::App) -> SettingsSection {
    let chatgpt = cx.stores().chatgpt().read(cx);
    let section = SettingsSection::titled("ChatGPT");
    let continue_with = |enable_plan: bool| {
        Button::new(if enable_plan {
            "enable-chatgpt-plan"
        } else {
            "sign-in-chatgpt"
        })
        .outline()
        .small()
        .label(if enable_plan {
            "Enable ChatGPT plan"
        } else {
            "Continue with ChatGPT"
        })
        .on_click(move |_, _, cx| {
            cx.stores()
                .chatgpt()
                .clone()
                .update(cx, |chatgpt, cx| chatgpt.sign_in(enable_plan, cx))
        })
    };
    let manage_usage = || {
        Button::new("chatgpt-manage-usage")
            .ghost()
            .small()
            .icon(IconName::ExternalLink)
            .label("Manage usage")
            .on_click(|_, _, cx| cx.open_url(CHATGPT_USAGE_URL))
    };
    const PITCH: &str = "Use your ChatGPT plan for Codex reviews. Reviews count toward the plan’s usage limits; Switchfold sees nothing else in ChatGPT.";
    let pitch = match chatgpt.notice() {
        Some(notice) => format!("{notice} {PITCH}"),
        None => PITCH.to_string(),
    };
    let account_row = |chatgpt: &app_state_ui::ChatGptStore, line: &str| {
        let email = chatgpt
            .status()
            .account
            .as_ref()
            .and_then(|account| account.email.clone())
            .unwrap_or_else(|| "ChatGPT account".into());
        SettingsRow::with_title_element(
            div()
                .id("chatgpt-account")
                .aria_label(SharedString::from(email.clone()))
                .test_support()
                .font_weight(FontWeight::MEDIUM)
                .child(SharedString::from(email)),
        )
        .description(
            div()
                .id("chatgpt-plan-use")
                .aria_label(SharedString::from(line.to_string()))
                .test_support()
                .child(SharedString::from(line.to_string())),
        )
    };
    match chatgpt.state() {
        ChatGptState::Unavailable => section,
        ChatGptState::Checking => section.row(
            SettingsRow::new("ChatGPT plan")
                .description("Checking the saved sign-in…")
                .trailing(Spinner::new().small()),
        ),
        ChatGptState::SignedOut => section.row(
            SettingsRow::new("ChatGPT plan")
                .description(pitch)
                .trailing(continue_with(false)),
        ),
        ChatGptState::Failed(error) => section.row(
            SettingsRow::new("ChatGPT plan")
                .description(format!("{error} {PITCH}"))
                .trailing(continue_with(false)),
        ),
        ChatGptState::SigningIn => section.row(
            SettingsRow::new("ChatGPT plan")
                .description("Finish signing in in your browser.")
                .trailing(Spinner::new().small())
                .trailing(
                    Button::new("cancel-chatgpt-sign-in")
                        .ghost()
                        .small()
                        .label("Cancel")
                        .on_click(|_, _, cx| {
                            cx.stores()
                                .chatgpt()
                                .clone()
                                .update(cx, |chatgpt, cx| chatgpt.cancel_sign_in(cx))
                        }),
                ),
        ),
        ChatGptState::PlanNotEnabled => section.row(
            account_row(
                chatgpt,
                "Signed in, but ChatGPT plan use isn’t enabled, so Codex reviews can’t use it.",
            )
            .trailing(continue_with(true))
            .trailing(sign_out_button()),
        ),
        ChatGptState::SignedIn => section
            .row(
                account_row(chatgpt, "Using ChatGPT plan for Codex reviews")
                    .trailing(StatusTag::new(Tone::Success, "Connected").icon(IconName::Check))
                    .trailing(sign_out_button()),
            )
            .row(
                SettingsRow::new("Usage")
                    .description("Review usage and this app’s limit in ChatGPT settings.")
                    .trailing(manage_usage()),
            ),
    }
}

fn sign_out_button() -> Button {
    Button::new("chatgpt-sign-out")
        .outline()
        .small()
        .label("Sign out")
        .on_click(|_, window, cx| confirm_chatgpt_sign_out(window, cx))
}

fn confirm_chatgpt_sign_out(window: &mut Window, cx: &mut gpui_kit::App) {
    window.open_alert_dialog(cx, |alert, _, _| {
        alert
            .title("Sign out of ChatGPT?")
            .description(
                "Codex reviews stop using your ChatGPT plan, and Switchfold asks OpenAI to end its session. The Codex CLI’s own sign-in isn’t affected.",
            )
            .confirm()
            .button_props(
                DialogButtonProps::default()
                    .ok_text("Sign out")
                    .ok_variant(ButtonVariant::Danger)
                    .cancel_text("Cancel"),
            )
            .on_ok(|_, _, cx| {
                cx.stores()
                    .chatgpt()
                    .clone()
                    .update(cx, |chatgpt, cx| chatgpt.sign_out(cx));
                true
            })
    });
}

fn confirm_sign_out(login: String, host: String, window: &mut Window, cx: &mut gpui_kit::App) {
    window.open_alert_dialog(cx, move |alert, _, _| {
        let (login, host) = (login.clone(), host.clone());
        alert
            .title(format!("Sign out of {login}?"))
            .description(format!(
                "Pull requests from {host} stop loading for this account. A stored token is deleted from the Keychain."
            ))
            .confirm()
            .button_props(
                DialogButtonProps::default()
                    .ok_text("Sign out")
                    .ok_variant(ButtonVariant::Danger)
                    .cancel_text("Cancel"),
            )
            .on_ok(move |_, _, cx| {
                let (login, host) = (login.clone(), host.clone());
                cx.stores()
                    .settings()
                    .clone()
                    .update(cx, |settings, cx| settings.sign_out(&login, &host, cx));
                true
            })
    });
}

impl Render for AccountsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let accounts: Vec<Account> = cx.stores().settings().read(cx).accounts().to_vec();
        let rows: Vec<_> = accounts
            .iter()
            .enumerate()
            .map(|(ix, account)| self.render_account(account, ix == 0, cx))
            .collect();
        let view = cx.entity();
        let page = SettingsPage::new(
            "accounts-page",
            "Accounts",
            "GitHub accounts used to load pull requests. The first one is the default for new repositories. ChatGPT can pay for Codex reviews.",
        )
        .child(
            SettingsSection::new()
                .rows(rows)
                .after(
                    Button::new("sign-in-github")
                        .outline()
                        .small()
                        .icon(IconName::Github)
                        .label("Sign in with GitHub…")
                        .on_click(|_, window, cx| github_auth_ui::sign_in_with_github(window, cx)),
                )
                .after(
                    Button::new("add-token")
                        .ghost()
                        .small()
                        .icon(IconName::KeyRound)
                        .label("Add token…")
                        .on_click(move |_, window, cx| view.update(cx, |this, cx| this.show_token_form(window, cx))),
                ),
        );
        let page = match &self.token_form {
            Some(form) => page.child(form.clone()),
            None => page,
        };
        page.child(chatgpt_section(cx))
    }
}
