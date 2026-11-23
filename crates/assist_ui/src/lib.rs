//! ChatGPT's work in the app besides reviews: which triage provider runs, the inbox and
//! push summaries, merging duplicate findings, explaining failed checks and suggesting
//! how to review. [`AssistStore`] decides when to ask, keeps the answers, and counts
//! calls against the daily cap.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use app_state_ui::{PullRequestStoreEvent, StoresExt as _};
use chatgpt_assist::{
    Assistant, Budget, BudgetSnapshot, ChatGptTriage, CheckExplanation, FindingBrief, JevPrep,
    ReviewOption, ReviewSuggestion,
};
use gpui_kit::{App, AppContext as _, Context, Entity, Global, Subscription, Task};
use pr_model::PullRequestKey;
use review_model::{PullRequestDetail, TimelineItem};
use settings_model::{CHATGPT_TRIAGE_PROVIDER, ChatGptAssistSettings};
use triage::TriageProvider;
use triage_ui::TriageStoreExt as _;

/// Background requests in flight at once; the reviewer's own requests don't wait.
const CONCURRENCY: usize = 2;

/// Inbox pull requests summarized, newest first; the rest wait until they rise.
const INBOX_SUMMARIES: usize = 30;

/// How often the day's count is saved while calls go out.
const SAVE_EVERY: Duration = Duration::from_secs(30);

/// An answer asked for on demand.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked<T> {
    /// The request is out.
    Asking,
    /// ChatGPT answered.
    Answered(T),
    /// No answer, for the reason given.
    Failed(String),
}

/// What the latest push changed, summarized.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Digest {
    /// The reviewer reviewed before this push, so it is news since then.
    pub since_your_review: bool,
    /// The summary itself.
    pub text: String,
}

/// Background work, one call each.
#[derive(Clone, Debug)]
enum Job {
    Summary(PullRequestKey, String),
    Digest(PullRequestKey, String),
    Merge(PullRequestKey, String),
}

impl Job {
    fn id(&self) -> String {
        match self {
            Job::Summary(key, _) => format!("summary:{}", key.id()),
            Job::Digest(key, _) => format!("digest:{}", key.id()),
            Job::Merge(key, _) => format!("merge:{}", key.id()),
        }
    }
}

/// What is saved between runs: the day's count, so a restart doesn't reset the cap,
/// and the answers, keyed by what they were asked about.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Saved {
    budget: BudgetSnapshot,
    /// Pull request id → (input fingerprint, one-line summary).
    summaries: HashMap<String, (String, String)>,
    /// Pull request id → (head sha, since your review, digest).
    digests: HashMap<String, (String, bool, String)>,
}

/// ChatGPT's answers besides reviews, and the queue that asks for them.
pub struct AssistStore {
    budget: Arc<Budget>,
    saved: Saved,
    explanations: HashMap<String, Asked<CheckExplanation>>,
    suggestions: HashMap<String, Asked<ReviewSuggestion>>,
    /// Pull request id → finding ids already offered for merging.
    merge_asked: HashMap<String, String>,
    queue: VecDeque<Job>,
    queued: HashSet<String>,
    running: usize,
    last_error: Option<String>,
    path: Option<PathBuf>,
    _save: Task<()>,
    _subscriptions: Vec<Subscription>,
}

struct AssistGlobal(Entity<AssistStore>);

impl Global for AssistGlobal {}

/// The day's budget, apart from the store: the triage provider is chosen while the
/// store itself may be updating, and must not read it.
struct BudgetGlobal(Arc<Budget>);

impl Global for BudgetGlobal {}

/// Access to the installed [`AssistStore`].
pub trait AssistExt {
    /// The store, once [`AssistStore::install`] ran.
    fn assist(&self) -> Option<Entity<AssistStore>>;
}

impl AssistExt for App {
    fn assist(&self) -> Option<Entity<AssistStore>> {
        self.try_global::<AssistGlobal>()
            .map(|global| global.0.clone())
    }
}

fn settings(cx: &App) -> ChatGptAssistSettings {
    cx.stores()
        .settings()
        .read(cx)
        .preferences()
        .chatgpt_assist
        .clone()
}

/// The model and effort the features ask with: the chosen ones when the account still
/// offers them, else the first model listed and its default effort.
pub fn model_and_effort(cx: &App) -> Option<(String, Option<String>)> {
    let chatgpt = cx.stores().chatgpt().read(cx);
    let models = &chatgpt.status().models;
    let chosen = settings(cx);
    let model = chosen
        .model
        .as_deref()
        .and_then(|id| models.iter().find(|model| model.id == id))
        .or(models.first())?;
    let effort = chosen
        .effort
        .filter(|effort| model.efforts.iter().any(|offered| &offered.value == effort))
        .or_else(|| model.default_effort.clone())
        .or_else(|| model.efforts.first().map(|effort| effort.value.clone()));
    Some((model.id.clone(), effort))
}

/// The assistant to ask with, when ChatGPT is signed in with plan use.
pub fn assistant(cx: &App) -> Option<Assistant> {
    let backend = cx.stores().chatgpt().read(cx).backend()?;
    let (model, effort) = model_and_effort(cx)?;
    let budget = cx.try_global::<BudgetGlobal>()?.0.clone();
    Some(Assistant::new(backend, model, effort, budget))
}

/// The triage provider the settings ask for, from what is offered: ChatGPT itself, or
/// TypeSafe with what it sees prepared first.
fn compose(
    offered: &HashMap<String, Arc<dyn TriageProvider>>,
    cx: &App,
) -> Option<(String, Arc<dyn TriageProvider>)> {
    let preferences = cx.stores().settings().read(cx).preferences();
    if preferences.triage.provider == CHATGPT_TRIAGE_PROVIDER {
        let assistant = assistant(cx)?;
        return Some((
            format!("chatgpt:{}", assistant.model_key()),
            Arc::new(ChatGptTriage::new(assistant)),
        ));
    }
    let inner = offered.get(&preferences.triage.provider)?.clone();
    let inner_key = triage_ui::provider_key(&inner);
    let assist = &preferences.chatgpt_assist;
    if assist.describe_for_jev
        && let Some(assistant) = assistant(cx)
    {
        return Some((
            format!("described:{inner_key}:{}", assistant.model_key()),
            Arc::new(JevPrep::new(inner, Some(assistant))),
        ));
    }
    if assist.redact_for_jev || assist.describe_for_jev {
        return Some((
            format!("redacted:{inner_key}"),
            Arc::new(JevPrep::new(inner, None)),
        ));
    }
    Some((inner_key, inner))
}

fn fingerprint(value: &impl serde::Serialize) -> String {
    let text = serde_json::to_string(value).unwrap_or_default();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash = (hash ^ byte as u64).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// The commits of the latest push and the patch of the files it touched, and whether
/// the viewer reviewed before it. `None` without a push.
fn latest_push(detail: &PullRequestDetail, viewer: &str) -> Option<(Vec<String>, String, bool)> {
    let push = detail
        .timeline
        .iter()
        .rposition(|item| matches!(item, TimelineItem::Pushed { .. }))?;
    let TimelineItem::Pushed { commits, .. } = &detail.timeline[push] else {
        return None;
    };
    let reviewed_before = detail.timeline[..push]
        .iter()
        .any(|item| matches!(item, TimelineItem::Reviewed { actor, .. } if actor.login == viewer));
    let patch: String = detail.timeline[push..]
        .iter()
        .filter_map(|item| match item {
            TimelineItem::File { path } => detail.file(path),
            _ => None,
        })
        .map(acp_client::unified_patch)
        .collect();
    Some((commits.clone(), patch, reviewed_before))
}

impl AssistStore {
    /// Creates the store, loads what was saved under `cache_dir`, and has it choose the
    /// triage provider from now on.
    pub fn install(cache_dir: Option<PathBuf>, cx: &mut App) -> Entity<AssistStore> {
        let path = cache_dir.map(|dir| dir.join("chatgpt-assist.json"));
        let saved: Saved = path
            .as_ref()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let cap = settings(cx).daily_cap;
        let budget = Arc::new(if saved.budget.cap == 0 {
            Budget::new(cap)
        } else {
            Budget::restore(BudgetSnapshot {
                cap,
                ..saved.budget.clone()
            })
        });
        cx.set_global(BudgetGlobal(budget.clone()));
        let pull_requests = cx.stores().pull_requests().clone();
        let settings_store = cx.stores().settings().clone();
        let chatgpt = cx.stores().chatgpt().clone();
        let store = cx.new(|cx: &mut Context<AssistStore>| {
            let subscriptions = vec![
                cx.subscribe(
                    &pull_requests,
                    |this: &mut AssistStore, _, event, cx| match event {
                        PullRequestStoreEvent::ListChanged => this.scan_list(cx),
                        PullRequestStoreEvent::DetailChanged(key) => this.scan_detail(key, cx),
                    },
                ),
                cx.observe(&settings_store, |this: &mut AssistStore, _, cx| {
                    this.budget.set_cap(settings(cx).daily_cap);
                    this.recompose_triage(cx);
                    this.scan_list(cx);
                    cx.notify();
                }),
                cx.observe(&chatgpt, |this: &mut AssistStore, _, cx| {
                    this.recompose_triage(cx);
                    this.scan_list(cx);
                    cx.notify();
                }),
            ];
            AssistStore {
                budget,
                saved,
                explanations: HashMap::new(),
                suggestions: HashMap::new(),
                merge_asked: HashMap::new(),
                queue: VecDeque::new(),
                queued: HashSet::new(),
                running: 0,
                last_error: None,
                path,
                _save: Self::save_loop(cx),
                _subscriptions: subscriptions,
            }
        });
        cx.set_global(AssistGlobal(store.clone()));
        if let Some(triage) = cx.triage() {
            triage.update(cx, |triage, cx| {
                triage.set_composer(std::rc::Rc::new(compose), cx)
            });
        }
        store
    }

    fn recompose_triage(&self, cx: &mut Context<Self>) {
        if let Some(triage) = cx.triage() {
            triage.update(cx, |triage, cx| triage.recompose(cx));
        }
    }

    /// Where today's budget stands.
    pub fn budget(&self) -> BudgetSnapshot {
        self.budget.snapshot()
    }

    /// Lets calls go out again after the plan's usage limit stopped them.
    pub fn resume(&mut self, cx: &mut Context<Self>) {
        self.budget.resume();
        self.last_error = None;
        self.scan_list(cx);
        self.pump(cx);
        cx.notify();
    }

    /// The last background failure, until the next success.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// The one-line summary of pull request `key`.
    pub fn summary(&self, key: &PullRequestKey) -> Option<&str> {
        self.saved
            .summaries
            .get(&key.id())
            .map(|(_, summary)| summary.as_str())
    }

    /// What the latest push of `key` changed, for its current head.
    pub fn digest(&self, key: &PullRequestKey, cx: &App) -> Option<Digest> {
        let head = cx
            .stores()
            .pull_requests()
            .read(cx)
            .loaded_detail(key)?
            .commits
            .last()?
            .sha
            .clone();
        let (sha, since_your_review, text) = self.saved.digests.get(&key.id())?;
        (*sha == head).then(|| Digest {
            since_your_review: *since_your_review,
            text: text.clone(),
        })
    }

    /// The explanation of check `check_id` of `key`, once asked for.
    pub fn explanation(
        &self,
        key: &PullRequestKey,
        check_id: &str,
    ) -> Option<&Asked<CheckExplanation>> {
        self.explanations.get(&format!("{}#{check_id}", key.id()))
    }

    /// Asks ChatGPT why check `check_id` of `key` failed, from the end of its log.
    pub fn explain(&mut self, key: &PullRequestKey, check_id: &str, cx: &mut Context<Self>) {
        let id = format!("{}#{check_id}", key.id());
        let Some(assistant) = assistant(cx) else {
            self.explanations.insert(
                id,
                Asked::Failed("Continue with ChatGPT in Settings › Accounts first.".into()),
            );
            cx.notify();
            return;
        };
        let Some(check) = cx
            .stores()
            .pull_requests()
            .read(cx)
            .loaded_detail(key)
            .and_then(|detail| detail.checks.iter().find(|check| check.id == check_id))
            .cloned()
        else {
            return;
        };
        let lines: Vec<String> = check
            .steps
            .iter()
            .filter(|step| step.status == pr_model::CheckStatus::Failed)
            .flat_map(|step| {
                std::iter::once(format!("## {}", step.name))
                    .chain(step.log.iter().map(|line| line.text.clone()))
            })
            .collect();
        let tail = lines[lines.len().saturating_sub(150)..].join("\n");
        let name = check.name.clone();
        self.explanations.insert(id.clone(), Asked::Asking);
        cx.notify();
        let ask =
            cx.background_spawn(
                async move { chatgpt_assist::explain_check(&assistant, &name, &tail) },
            );
        cx.spawn(async move |this, cx| {
            let answer = ask.await;
            this.update(cx, |this, cx| {
                this.explanations.insert(
                    id,
                    match answer {
                        Ok(explanation) => Asked::Answered(explanation),
                        Err(error) => Asked::Failed(error.to_string()),
                    },
                );
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The suggested way to review `key`, once asked for.
    pub fn suggestion(&self, key: &PullRequestKey) -> Option<&Asked<ReviewSuggestion>> {
        self.suggestions.get(&key.id())
    }

    /// Asks ChatGPT how to review `key` with one of `options`, once per pull request.
    pub fn suggest(
        &mut self,
        key: &PullRequestKey,
        options: Vec<ReviewOption>,
        cx: &mut Context<Self>,
    ) {
        if !settings(cx).suggest_review
            || self.suggestions.contains_key(&key.id())
            || options.is_empty()
        {
            return;
        }
        let Some(assistant) = assistant(cx) else {
            return;
        };
        let Some(pull_request) = cx
            .stores()
            .pull_requests()
            .read(cx)
            .pull_request(key)
            .cloned()
        else {
            return;
        };
        let facts = serde_json::json!(triage_ui::pull_request_input(&pull_request));
        let id = key.id();
        self.suggestions.insert(id.clone(), Asked::Asking);
        cx.notify();
        let ask = cx.background_spawn(async move {
            chatgpt_assist::suggest_review(&assistant, &facts, &options)
        });
        cx.spawn(async move |this, cx| {
            let answer = ask.await;
            this.update(cx, |this, cx| {
                this.suggestions.insert(
                    id,
                    match answer {
                        Ok(suggestion) => Asked::Answered(suggestion),
                        Err(error) => Asked::Failed(error.to_string()),
                    },
                );
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn enqueue(&mut self, job: Job, cx: &mut Context<Self>) {
        if self.queued.insert(job.id()) {
            self.queue.push_back(job);
            self.pump(cx);
        }
    }

    fn scan_list(&mut self, cx: &mut Context<Self>) {
        if !settings(cx).inbox_summaries || assistant(cx).is_none() {
            return;
        }
        let jobs: Vec<Job> = cx
            .stores()
            .pull_requests()
            .read(cx)
            .pull_requests()
            .iter()
            .filter(|pr| pr.is_in(pr_model::Inbox::AllOpen))
            .take(INBOX_SUMMARIES)
            .filter_map(|pr| {
                let print = fingerprint(&triage_ui::pull_request_input(pr));
                let current = self
                    .saved
                    .summaries
                    .get(&pr.key.id())
                    .is_some_and(|(asked, _)| *asked == print);
                (!current).then(|| Job::Summary(pr.key.clone(), print))
            })
            .collect();
        for job in jobs {
            self.enqueue(job, cx);
        }
    }

    fn scan_detail(&mut self, key: &PullRequestKey, cx: &mut Context<Self>) {
        let wanted = settings(cx);
        if assistant(cx).is_none() {
            return;
        }
        let store = cx.stores().pull_requests().read(cx);
        let Some(detail) = store.loaded_detail(key) else {
            return;
        };
        let mut jobs = Vec::new();
        if wanted.push_digest
            && let Some(head) = detail.commits.last().map(|commit| commit.sha.clone())
            && latest_push(detail, "").is_some()
            && self
                .saved
                .digests
                .get(&key.id())
                .is_none_or(|(sha, _, _)| *sha != head)
        {
            jobs.push(Job::Digest(key.clone(), head));
        }
        if wanted.merge_findings {
            let briefs = briefs(detail);
            let ids = briefs
                .iter()
                .map(|brief| brief.id.as_str())
                .collect::<Vec<_>>()
                .join(",");
            if !chatgpt_assist::candidate_groups(&briefs).is_empty()
                && self.merge_asked.get(&key.id()) != Some(&ids)
            {
                jobs.push(Job::Merge(key.clone(), ids));
            }
        }
        for job in jobs {
            self.enqueue(job, cx);
        }
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        while self.running < CONCURRENCY {
            let Some(assistant) = assistant(cx) else {
                return;
            };
            let Some(job) = self.queue.pop_front() else {
                return;
            };
            let input = self.input(&job, cx);
            self.running += 1;
            let task = cx.background_spawn(async move {
                let answer = match (&job, input) {
                    (_, None) => Ok(Answer::Nothing),
                    (
                        Job::Summary(..),
                        Some(Input::Summary {
                            title,
                            description,
                            paths,
                        }),
                    ) => chatgpt_assist::summarize_pull_request(
                        &assistant,
                        &title,
                        &description,
                        &paths,
                    )
                    .map(Answer::Text),
                    (
                        Job::Digest(..),
                        Some(Input::Digest {
                            title,
                            commits,
                            patch,
                            since,
                        }),
                    ) => chatgpt_assist::digest_push(&assistant, &title, &commits, &patch)
                        .map(|text| Answer::Digest(since, text)),
                    (Job::Merge(..), Some(Input::Merge(briefs))) => {
                        chatgpt_assist::merge_duplicates(&assistant, &briefs).map(Answer::Groups)
                    }
                    _ => Ok(Answer::Nothing),
                };
                (job, answer)
            });
            cx.spawn(async move |this, cx| {
                let (job, answer) = task.await;
                this.update(cx, |this, cx| this.finish(job, answer, cx))
                    .ok();
            })
            .detach();
        }
    }

    fn input(&self, job: &Job, cx: &App) -> Option<Input> {
        let store = cx.stores().pull_requests().read(cx);
        match job {
            Job::Summary(key, _) => {
                let input = triage_ui::pull_request_input(store.pull_request(key)?);
                Some(Input::Summary {
                    title: input.title,
                    description: input.description,
                    paths: input.paths,
                })
            }
            Job::Digest(key, _) => {
                let detail = store.loaded_detail(key)?;
                let viewer = cx.stores().settings().read(cx).viewer_actor().login;
                let (commits, patch, since) = latest_push(detail, &viewer)?;
                Some(Input::Digest {
                    title: detail.summary.title.clone(),
                    commits,
                    patch,
                    since,
                })
            }
            Job::Merge(key, _) => Some(Input::Merge(briefs(store.loaded_detail(key)?))),
        }
    }

    fn finish(
        &mut self,
        job: Job,
        answer: Result<Answer, chatgpt_assist::AssistError>,
        cx: &mut Context<Self>,
    ) {
        self.running -= 1;
        self.queued.remove(&job.id());
        match (job, answer) {
            (Job::Summary(key, print), Ok(Answer::Text(summary))) => {
                self.saved.summaries.insert(key.id(), (print, summary));
                self.last_error = None;
            }
            (Job::Digest(key, head), Ok(Answer::Digest(since, text))) => {
                self.saved.digests.insert(key.id(), (head, since, text));
                self.last_error = None;
            }
            (Job::Merge(key, ids), Ok(Answer::Groups(groups))) => {
                self.merge_asked.insert(key.id(), ids);
                if !groups.is_empty() {
                    cx.stores()
                        .pull_requests()
                        .clone()
                        .update(cx, |store, cx| store.merge_findings(&key, &groups, cx));
                }
                self.last_error = None;
            }
            (_, Ok(_)) => {}
            (_, Err(error)) => {
                self.last_error = Some(error.to_string());
                if matches!(
                    error,
                    chatgpt_assist::AssistError::Paused(_)
                        | chatgpt_assist::AssistError::OverBudget
                ) {
                    self.queue.clear();
                    self.queued.clear();
                }
            }
        }
        cx.notify();
        self.pump(cx);
    }

    fn save_loop(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SAVE_EVERY).await;
                if this.update(cx, |this, _| this.save()).is_err() {
                    break;
                }
            }
        })
    }

    fn save(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        self.saved.budget = self.budget.snapshot();
        if let Ok(bytes) = serde_json::to_vec(&self.saved) {
            std::fs::write(path, bytes).ok();
        }
    }
}

/// What a background job sends, read on the UI thread.
enum Input {
    Summary {
        title: String,
        description: String,
        paths: Vec<String>,
    },
    Digest {
        title: String,
        commits: Vec<String>,
        patch: String,
        since: bool,
    },
    Merge(Vec<FindingBrief>),
}

enum Answer {
    Nothing,
    Text(String),
    Digest(bool, String),
    Groups(Vec<Vec<String>>),
}

/// The findings still in play, as merging sees them: not dismissed and not already
/// merged into another.
fn briefs(detail: &PullRequestDetail) -> Vec<FindingBrief> {
    detail
        .findings
        .iter()
        .filter(|finding| {
            finding.state != review_model::FindingState::Dismissed && finding.merged_into.is_none()
        })
        .map(|finding| {
            FindingBrief::new(
                finding.id.clone(),
                finding.agent.login.clone(),
                finding.path.clone(),
                finding.line,
                finding.body.clone(),
            )
        })
        .collect()
}
