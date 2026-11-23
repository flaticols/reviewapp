use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{App, AppContext as _, Context, Task};
use openai_account::{Access, ChatGptBackend, Status};

/// Where the ChatGPT sign-in stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatGptState {
    /// Reading the saved sign-in for the first time.
    Checking,
    /// There is no ChatGPT sign-in to offer here.
    Unavailable,
    /// No ChatGPT account is signed in.
    SignedOut,
    /// The browser is open on ChatGPT's sign-in page.
    SigningIn,
    /// Codex reviews spend the ChatGPT plan.
    SignedIn,
    /// Signed in, but the user didn't grant ChatGPT plan use, so reviews can't spend it.
    PlanNotEnabled,
    /// Reading the account or signing in failed, for the reason given.
    Failed(String),
}

/// How often the store checks whether the access token needs renewing. Tokens last an
/// hour and are renewed with fifteen minutes left.
const RENEW_CHECK: Duration = Duration::from_secs(60);

/// The ChatGPT account Codex reviews spend, through Sign in with ChatGPT. Keeps the
/// access token renewed while the app runs.
pub struct ChatGptStore {
    backend: Option<Arc<dyn ChatGptBackend>>,
    state: ChatGptState,
    status: Status,
    refreshing: bool,
    /// The last sign-in completed and its welcome hasn't been shown yet.
    welcome_pending: bool,
    /// Something the reviewer should know about the last sign-out.
    notice: Option<String>,
    _task: Option<Task<()>>,
    _renew: Option<Task<()>>,
}

impl ChatGptStore {
    /// A store reading the account through `backend`; `None` offers no sign-in.
    pub fn new(backend: Option<Arc<dyn ChatGptBackend>>, cx: &mut Context<Self>) -> Self {
        let mut store = Self {
            backend,
            state: ChatGptState::Checking,
            status: Status::default(),
            refreshing: false,
            welcome_pending: false,
            notice: None,
            _task: None,
            _renew: None,
        };
        store.refresh(cx);
        store._renew = store.backend.is_some().then(|| Self::renew_loop(cx));
        store
    }

    /// Where the sign-in stands.
    pub fn state(&self) -> &ChatGptState {
        &self.state
    }

    /// The account and models as last read.
    pub fn status(&self) -> &Status {
        &self.status
    }

    /// Whether reviews spend the ChatGPT plan.
    pub fn is_signed_in(&self) -> bool {
        self.state == ChatGptState::SignedIn
    }

    /// The token a Codex review runs with, when signed in.
    pub fn access(&self) -> Option<&Access> {
        self.status.access.as_ref().filter(|_| self.is_signed_in())
    }

    /// The sign-in the app's other ChatGPT features ask through. One instance for the
    /// whole app: refresh tokens rotate, and its lock keeps renewals from racing.
    pub fn backend(&self) -> Option<Arc<dyn ChatGptBackend>> {
        self.backend.clone().filter(|_| self.is_signed_in())
    }

    /// The Responses API base a review's Codex sends to.
    pub fn api_base(&self) -> Option<String> {
        self.backend.as_ref().map(|backend| backend.api_base())
    }

    /// What the reviewer should know about the last sign-out, such as an unconfirmed
    /// revocation.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// True once after a sign-in completes, so the app shows its welcome a single time.
    pub fn take_welcome(&mut self) -> bool {
        std::mem::take(&mut self.welcome_pending)
    }

    /// Reads the account again, keeping what is shown until the answer arrives. Does
    /// nothing while signing in or already reading.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(backend) = self.backend.clone() else {
            self.state = ChatGptState::Unavailable;
            cx.notify();
            return;
        };
        if self.refreshing || self.state == ChatGptState::SigningIn {
            return;
        }
        self.refreshing = true;
        let read = cx.background_spawn(backend.status());
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |this, cx| this.show(result, cx)).ok();
        }));
    }

    fn show(&mut self, result: Result<Status, String>, cx: &mut Context<Self>) {
        self.refreshing = false;
        match result {
            Ok(status) => {
                self.state = match (&status.account, status.plan_enabled) {
                    (None, _) => ChatGptState::SignedOut,
                    (Some(_), true) => ChatGptState::SignedIn,
                    (Some(_), false) => ChatGptState::PlanNotEnabled,
                };
                self.status = status;
            }
            Err(error) => {
                self.state = ChatGptState::Failed(error);
                self.status = Status::default();
            }
        }
        cx.notify();
    }

    /// Renews the access token before it expires, so a review always starts with most
    /// of its hour left.
    fn renew_loop(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(RENEW_CHECK).await;
                let Ok(Some(backend)) = this.update(cx, |this, _| {
                    this.is_signed_in().then(|| this.backend.clone()).flatten()
                }) else {
                    if this.upgrade().is_none() {
                        break;
                    }
                    continue;
                };
                let renewed = cx.background_spawn(backend.access()).await;
                // Most checks find the token still good; only a change is news.
                let updated = this.update(cx, |this, cx| match renewed {
                    Ok(Some(access)) => {
                        if this.status.access.as_ref() != Some(&access) {
                            this.status.access = Some(access);
                            cx.notify();
                        }
                    }
                    Ok(None) => this.show(Ok(Status::default()), cx),
                    Err(error) => this.show(Err(error), cx),
                });
                if updated.is_err() {
                    break;
                }
            }
        })
    }

    /// Opens ChatGPT's sign-in page in the browser and waits for it to come back.
    /// `enable_plan` asks again for plan use the user declined before.
    pub fn sign_in(&mut self, enable_plan: bool, cx: &mut Context<Self>) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        self.state = ChatGptState::SigningIn;
        self.refreshing = false;
        self.notice = None;
        let start = cx.background_spawn(backend.start_login(enable_plan));
        self._task = Some(cx.spawn(async move |this, cx| {
            let login = match start.await {
                Ok(login) => login,
                Err(error) => {
                    this.update(cx, |this, cx| this.show(Err(error), cx)).ok();
                    return;
                }
            };
            let url = login.auth_url.clone();
            cx.update(|cx: &mut App| cx.open_url(&url));
            let finished = cx.background_spawn(login.finished).await;
            this.update(cx, |this, cx| match finished {
                Ok(()) => {
                    this.state = ChatGptState::Checking;
                    this.welcome_pending = true;
                    this.refresh(cx);
                }
                Err(error) => this.show(Err(error), cx),
            })
            .ok();
        }));
        cx.notify();
    }

    /// Stops waiting for the browser; the sign-in page stops working.
    pub fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        if self.state != ChatGptState::SigningIn {
            return;
        }
        self._task = None;
        self.state = ChatGptState::SignedOut;
        cx.notify();
    }

    /// Ends the ChatGPT session: revokes it with OpenAI and forgets its tokens. The
    /// Codex CLI's own sign-in isn't touched.
    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        let sign_out = cx.background_spawn(backend.sign_out());
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = sign_out.await;
            this.update(cx, |this, cx| match result {
                Ok(out) => {
                    this.notice = (!out.revoked).then(|| {
                        "Signed out on this Mac, but OpenAI didn’t confirm the session ended. Disconnect Switchfold in ChatGPT settings to be sure.".to_string()
                    });
                    this.show(Ok(Status::default()), cx);
                }
                Err(error) => this.show(Err(error), cx),
            })
            .ok();
        }));
    }
}
