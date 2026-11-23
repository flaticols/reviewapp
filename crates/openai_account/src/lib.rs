//! Sign in with ChatGPT for Codex reviews, following OpenAI's ChatGPT plan usage flow
//! for open-source apps: Switchfold registers itself as the user's agent, keeps the OAuth
//! tokens in the Keychain, and hands Codex an access token so reviews spend the plan.
//!
//! Codex runs with its own `CODEX_HOME` that points it at the Responses API with that
//! token, so the Codex CLI's own sign-in is never read or changed.

mod codex_home;
mod oauth;
mod responses;
mod secrets;
mod status;

use std::sync::{Arc, Mutex};

use futures::FutureExt as _;
use futures::future::BoxFuture;

pub use codex_home::{ACCESS_TOKEN_ENV, CODEX_HOME_ENV, write_codex_home};
pub use oauth::{SignInWithChatGpt, SiwcConfig};
pub use responses::{RespondError, ResponseRequest, json_object};
pub use secrets::{FileSecrets, KeychainSecrets, Secrets};
pub use status::{Access, Account, Effort, Model, Status, effort_label};

/// A sign-in that has started: open `auth_url` in the browser, then await `finished`.
/// Dropping it cancels the sign-in.
pub struct Login {
    /// ChatGPT's sign-in page for this attempt.
    pub auth_url: String,
    /// Resolves once ChatGPT redirects back, with why it failed if it did.
    pub finished: BoxFuture<'static, Result<(), String>>,
}

/// How signing out went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignedOut {
    /// OpenAI confirmed the session can't be renewed. When false the tokens are gone
    /// from this Mac but the session may live on until the user disconnects the app in
    /// ChatGPT settings.
    pub revoked: bool,
}

/// Where the ChatGPT account comes from: OpenAI's sign-in, or a script in tests and
/// screenshots.
pub trait ChatGptBackend: Send + Sync + 'static {
    /// The signed-in account with its models, or `account: None` when signed out.
    /// Renews the access token first when it is about to expire.
    fn status(&self) -> BoxFuture<'static, Result<Status, String>>;
    /// A current access token for a review, renewed if it is about to expire; `None`
    /// when signed out or when plan use isn't granted.
    fn access(&self) -> BoxFuture<'static, Result<Option<Access>, String>>;
    /// Starts the browser sign-in. `enable_plan` asks for consent again, for an
    /// account that declined plan use the first time.
    fn start_login(&self, enable_plan: bool) -> BoxFuture<'static, Result<Login, String>>;
    /// Revokes the session and forgets its tokens; the registration stays for the next
    /// sign-in.
    fn sign_out(&self) -> BoxFuture<'static, Result<SignedOut, String>>;
    /// The Responses API base reviews send to with the access token.
    fn api_base(&self) -> String {
        "https://api.openai.com/v1".into()
    }
    /// One answer from a model on the ChatGPT plan, read through to completion.
    fn respond(&self, request: ResponseRequest)
    -> BoxFuture<'static, Result<String, RespondError>>;
}

/// Answers a scripted account gives, for tests and screenshots.
pub type ScriptedResponder =
    Arc<dyn Fn(&ResponseRequest) -> Result<String, RespondError> + Send + Sync>;

/// A ChatGPT account that signs in at once, for tests and screenshots. Starts signed out
/// unless built [`signed_in`](Self::signed_in).
#[derive(Clone)]
pub struct ScriptedAccount {
    signed_in: Status,
    state: Arc<Mutex<bool>>,
    auth_url: String,
    responder: ScriptedResponder,
    asked: Arc<Mutex<Vec<ResponseRequest>>>,
}

impl ScriptedAccount {
    /// An account that reads as `signed_in` once signed in.
    pub fn new(signed_in: Status) -> Self {
        Self {
            signed_in,
            state: Arc::default(),
            auth_url: "https://auth.openai.com/api/accounts/authorize?scripted".into(),
            responder: Arc::new(|_| Err(RespondError::Other("No scripted answer.".into()))),
            asked: Arc::default(),
        }
    }

    /// Answers requests with `responder`.
    pub fn with_responder(
        mut self,
        responder: impl Fn(&ResponseRequest) -> Result<String, RespondError> + Send + Sync + 'static,
    ) -> Self {
        self.responder = Arc::new(responder);
        self
    }

    /// Every request asked so far, oldest first.
    pub fn asked(&self) -> Vec<ResponseRequest> {
        self.asked.lock().expect("asked lock").clone()
    }

    /// Starts signed in.
    pub fn signed_in(self) -> Self {
        *self.state.lock().expect("state lock") = true;
        self
    }

    /// Whether the account is signed in now.
    pub fn is_signed_in(&self) -> bool {
        *self.state.lock().expect("state lock")
    }
}

impl ChatGptBackend for ScriptedAccount {
    fn status(&self) -> BoxFuture<'static, Result<Status, String>> {
        let status = if self.is_signed_in() {
            self.signed_in.clone()
        } else {
            Status::default()
        };
        futures::future::ready(Ok(status)).boxed()
    }

    fn access(&self) -> BoxFuture<'static, Result<Option<Access>, String>> {
        let access = self
            .is_signed_in()
            .then(|| self.signed_in.access.clone())
            .flatten();
        futures::future::ready(Ok(access)).boxed()
    }

    fn start_login(&self, _: bool) -> BoxFuture<'static, Result<Login, String>> {
        let state = self.state.clone();
        let login = Login {
            auth_url: self.auth_url.clone(),
            finished: async move {
                *state.lock().map_err(|error| error.to_string())? = true;
                Ok(())
            }
            .boxed(),
        };
        futures::future::ready(Ok(login)).boxed()
    }

    fn sign_out(&self) -> BoxFuture<'static, Result<SignedOut, String>> {
        *self.state.lock().expect("state lock") = false;
        futures::future::ready(Ok(SignedOut { revoked: true })).boxed()
    }

    fn respond(
        &self,
        request: ResponseRequest,
    ) -> BoxFuture<'static, Result<String, RespondError>> {
        let answer = if self.is_signed_in() {
            self.asked.lock().expect("asked lock").push(request.clone());
            (self.responder)(&request)
        } else {
            Err(RespondError::SignedOut)
        };
        futures::future::ready(answer).boxed()
    }
}
