//! Settings › ChatGPT: what ChatGPT does on the reviewer's plan besides Codex reviews,
//! with which model, and how many calls a day.

use app_state_ui::StoresExt as _;
use assist_ui::AssistExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Disableable as _, IndexPath, Sizable as _,
    button::{Button, ButtonVariants as _},
    select::{Select, SelectEvent, SelectState},
    switch::Switch,
};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window, div, rems,
};
use settings_model::{
    CHATGPT_DAILY_CAPS, CHATGPT_TRIAGE_PROVIDER, ChatGptAssistSettings, Preferences,
};
use widgets_ui::{SettingsPage, SettingsRow, SettingsSection};

/// Where ChatGPT's usage page is, from OpenAI's Sign in with ChatGPT guidelines.
const USAGE_URL: &str = "https://chatgpt.com/settings/usage";

type Choices = Entity<SelectState<Vec<SharedString>>>;

/// The ChatGPT page.
pub struct ChatGptPage {
    model: Option<Choices>,
    effort: Option<Choices>,
    cap: Choices,
    /// The models the pickers were built from, to rebuild when the account's change.
    built_for: Vec<String>,
    _selects: Vec<Subscription>,
    _subscriptions: Vec<Subscription>,
}

fn update(cx: &mut gpui_kit::App, change: impl FnOnce(&mut ChatGptAssistSettings) + 'static) {
    cx.stores().settings().clone().update(cx, |settings, cx| {
        settings.update_preferences(cx, |p| change(&mut p.chatgpt_assist))
    });
}

impl ChatGptPage {
    /// Creates the page.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = cx.stores().settings().clone();
        let chatgpt = cx.stores().chatgpt().clone();
        let mut subscriptions = vec![
            cx.observe_in(&settings, window, |this, _, window, cx| {
                this.build_pickers(window, cx)
            }),
            cx.observe_in(&chatgpt, window, |this, _, window, cx| {
                this.build_pickers(window, cx)
            }),
        ];
        if let Some(assist) = cx.assist() {
            subscriptions.push(cx.observe(&assist, |_, _, cx| cx.notify()));
        }
        let caps: Vec<SharedString> = CHATGPT_DAILY_CAPS
            .iter()
            .map(|cap| format!("{cap} calls a day").into())
            .collect();
        let current = settings.read(cx).preferences().chatgpt_assist.daily_cap;
        let cap = cx.new(|cx| {
            SelectState::new(
                caps,
                CHATGPT_DAILY_CAPS
                    .iter()
                    .position(|c| *c == current)
                    .map(IndexPath::new),
                window,
                cx,
            )
        });
        subscriptions.push(cx.subscribe(
            &cap,
            |_, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                if let SelectEvent::Confirm(Some(label)) = event
                    && let Some(cap) = CHATGPT_DAILY_CAPS
                        .iter()
                        .find(|cap| label.starts_with(&format!("{cap} ")))
                {
                    let cap = *cap;
                    update(cx, move |assist| assist.daily_cap = cap);
                }
            },
        ));
        let mut page = Self {
            model: None,
            effort: None,
            cap,
            built_for: Vec::new(),
            _selects: Vec::new(),
            _subscriptions: subscriptions,
        };
        page.build_pickers(window, cx);
        page
    }

    /// Builds the Model and Effort pickers from the account's models and the saved
    /// choice, again whenever either changes.
    fn build_pickers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chatgpt = cx.stores().chatgpt().read(cx);
        let models = chatgpt.status().models.clone();
        let Some((model_id, effort)) = assist_ui::model_and_effort(cx) else {
            self.model = None;
            self.effort = None;
            self.built_for.clear();
            cx.notify();
            return;
        };
        let signature: Vec<String> = models
            .iter()
            .map(|model| model.id.clone())
            .chain([model_id.clone(), effort.clone().unwrap_or_default()])
            .collect();
        if signature == self.built_for {
            cx.notify();
            return;
        }
        self.built_for = signature;
        self._selects.clear();
        let names: Vec<SharedString> = models
            .iter()
            .map(|model| model.name.clone().into())
            .collect();
        let selected = models.iter().position(|model| model.id == model_id);
        let model_select =
            cx.new(|cx| SelectState::new(names, selected.map(IndexPath::new), window, cx));
        let ids: Vec<String> = models.iter().map(|model| model.id.clone()).collect();
        self._selects.push(cx.subscribe(
            &model_select,
            move |_, select, event: &SelectEvent<Vec<SharedString>>, cx| {
                if let SelectEvent::Confirm(Some(_)) = event
                    && let Some(ix) = select.read(cx).selected_index(cx)
                    && let Some(id) = ids.get(ix.row).cloned()
                {
                    update(cx, move |assist| {
                        assist.model = Some(id);
                        assist.effort = None;
                    });
                }
            },
        ));
        self.model = Some(model_select);
        let efforts: Vec<String> = models
            .iter()
            .find(|model| model.id == model_id)
            .map(|model| {
                model
                    .efforts
                    .iter()
                    .map(|effort| effort.value.clone())
                    .collect()
            })
            .unwrap_or_default();
        self.effort = (!efforts.is_empty()).then(|| {
            let labels: Vec<SharedString> = efforts
                .iter()
                .map(|value| openai_account::effort_label(value).into())
                .collect();
            let selected =
                effort.and_then(|effort| efforts.iter().position(|value| *value == effort));
            let select =
                cx.new(|cx| SelectState::new(labels, selected.map(IndexPath::new), window, cx));
            self._selects.push(cx.subscribe(
                &select,
                move |_, select, event: &SelectEvent<Vec<SharedString>>, cx| {
                    if let SelectEvent::Confirm(Some(_)) = event
                        && let Some(ix) = select.read(cx).selected_index(cx)
                        && let Some(value) = efforts.get(ix.row).cloned()
                    {
                        update(cx, move |assist| assist.effort = Some(value));
                    }
                },
            ));
            select
        });
        cx.notify();
    }
}

fn switch_row(
    id: &'static str,
    title: &'static str,
    description: &'static str,
    checked: bool,
    disabled: bool,
    set: fn(&mut Preferences, bool),
) -> SettingsRow {
    SettingsRow::new(title).description(description).trailing(
        Switch::new(id)
            .checked(checked)
            .disabled(disabled)
            .accessibility_label(title)
            .on_change(move |checked, _, cx| {
                let checked = *checked;
                cx.stores().settings().clone().update(cx, |settings, cx| {
                    settings.update_preferences(cx, |p| set(p, checked))
                });
            }),
    )
}

impl Render for ChatGptPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let preferences = cx.stores().settings().read(cx).preferences().clone();
        let assist = preferences.chatgpt_assist.clone();
        let signed_in = cx.stores().chatgpt().read(cx).is_signed_in();
        let off = !signed_in;
        let page = SettingsPage::new(
            "chatgpt-page",
            "ChatGPT",
            "Your ChatGPT plan can help beyond Codex reviews. Each feature stays off until you turn it on, and every call counts toward the plan’s usage limits and the daily cap below. Codex reviews still run over ACP and aren’t counted here.",
        );
        let page = if signed_in {
            page
        } else {
            page.child(
                SettingsSection::new().row(
                    SettingsRow::new("Not signed in")
                        .description("Continue with ChatGPT to use your plan for these features.")
                        .trailing(
                            Button::new("chatgpt-page-sign-in")
                                .outline()
                                .small()
                                .label("Continue with ChatGPT")
                                .on_click(|_, _, cx| {
                                    cx.stores()
                                        .chatgpt()
                                        .clone()
                                        .update(cx, |chatgpt, cx| chatgpt.sign_in(false, cx))
                                }),
                        ),
                ),
            )
        };
        let budget = cx.assist().map(|assist| assist.read(cx).budget());
        let used: SharedString = budget
            .as_ref()
            .map(|budget| format!("{} of {} calls used today", budget.used, budget.cap))
            .unwrap_or_default()
            .into();
        let paused = budget.as_ref().and_then(|budget| budget.paused.clone());
        let last_error = cx
            .assist()
            .and_then(|assist| assist.read(cx).last_error().map(str::to_string));
        let mut usage = SettingsSection::titled("Usage")
            .row(
                SettingsRow::new("Using ChatGPT plan")
                    .description(
                        div()
                            .id("chatgpt-usage-today")
                            .aria_label(used.clone())
                            .test_support()
                            .child(used),
                    )
                    .trailing(
                        Button::new("chatgpt-page-manage-usage")
                            .ghost()
                            .small()
                            .icon(IconName::ExternalLink)
                            .label("Manage usage")
                            .on_click(|_, _, cx| cx.open_url(USAGE_URL)),
                    ),
            )
            .row(SettingsRow::new("Daily cap").description("Background work stops with a fifth left, so what you ask for still answers.").trailing(div().w(rems(11.)).child(Select::new(&self.cap).id("chatgpt-cap-select").small())));
        if let Some(why) = paused {
            usage = usage.row(
                SettingsRow::new("Paused at the plan’s usage limit")
                    .description(why)
                    .trailing(
                        Button::new("chatgpt-resume")
                            .outline()
                            .small()
                            .label("Resume")
                            .on_click(|_, _, cx| {
                                if let Some(assist) = cx.assist() {
                                    assist.update(cx, |assist, cx| assist.resume(cx));
                                }
                            }),
                    ),
            );
        } else if let Some(error) = last_error {
            usage = usage.row(SettingsRow::new("Last problem").description(error));
        }
        let mut model = SettingsSection::titled("Model");
        match (&self.model, &self.effort) {
            (Some(models), effort) => {
                model = model.row(
                    SettingsRow::new("Model")
                        .description("Used for every feature on this page.")
                        .trailing(
                            div()
                                .w(rems(13.))
                                .child(Select::new(models).id("chatgpt-model-select").small()),
                        ),
                );
                if let Some(effort) = effort {
                    model =
                        model.row(
                            SettingsRow::new("Effort")
                                .description("Lower is faster and spends less of the plan.")
                                .trailing(div().w(rems(13.)).child(
                                    Select::new(effort).id("chatgpt-effort-select").small(),
                                )),
                        );
                }
            }
            (None, _) => {
                model = model.row(
                    SettingsRow::new("Model").description("The models load once you’re signed in."),
                );
            }
        }
        page.child(usage)
            .child(model)
            .child(
                SettingsSection::titled("Triage")
                    .row(switch_row(
                        "chatgpt-triage",
                        "Rate with ChatGPT instead of TypeSafe",
                        "Findings, review threads and pull requests are rated by ChatGPT on the same scales. Its confidences are its own estimates, not calibrated like TypeSafe’s.",
                        preferences.triage.provider == CHATGPT_TRIAGE_PROVIDER,
                        off,
                        |p, on| {
                            p.triage.provider = if on { CHATGPT_TRIAGE_PROVIDER.into() } else { "typesafe".into() }
                        },
                    ))
                    .row(switch_row(
                        "redact-for-jev",
                        "Remove private details before TypeSafe sees them",
                        "Secrets, tokens, emails, URLs, hostnames, IP addresses and @mentions are replaced on this Mac. Costs no ChatGPT calls.",
                        assist.redact_for_jev,
                        false,
                        |p, on| p.chatgpt_assist.redact_for_jev = on,
                    ))
                    .row(switch_row(
                        "describe-for-jev",
                        "Let ChatGPT describe changes for TypeSafe",
                        "TypeSafe sees a short description instead of code, names and paths. ChatGPT sees the original to write it. One call per item.",
                        assist.describe_for_jev,
                        off,
                        |p, on| p.chatgpt_assist.describe_for_jev = on,
                    )),
            )
            .child(
                SettingsSection::titled("Reviews")
                    .row(switch_row(
                        "merge-findings",
                        "Merge duplicate findings from parallel agents",
                        "Findings from different agents on nearby lines of one file that describe the same problem show as one. Unmerge brings them back.",
                        assist.merge_findings,
                        off,
                        |p, on| p.chatgpt_assist.merge_findings = on,
                    ))
                    .row(switch_row(
                        "push-digest",
                        "Summarize the latest push",
                        "What changed since your last review, in the review’s right sidebar.",
                        assist.push_digest,
                        off,
                        |p, on| p.chatgpt_assist.push_digest = on,
                    ))
                    .row(switch_row(
                        "explain-checks",
                        "Explain failing checks",
                        "Adds Explain to a failed check’s log; asks only when you click it.",
                        assist.explain_checks,
                        off,
                        |p, on| p.chatgpt_assist.explain_checks = on,
                    ))
                    .row(switch_row(
                        "suggest-review",
                        "Suggest how to review",
                        "Review with an agent suggests an agent, model, effort and depth for the pull request.",
                        assist.suggest_review,
                        off,
                        |p, on| p.chatgpt_assist.suggest_review = on,
                    )),
            )
            .child(
                SettingsSection::titled("Inbox").row(switch_row(
                    "inbox-summaries",
                    "Summarize pull requests in the list",
                    "A one-line summary under each of the newest 30 open pull requests. Asked again only when one changes.",
                    assist.inbox_summaries,
                    off,
                    |p, on| p.chatgpt_assist.inbox_summaries = on,
                )),
            )
    }
}
