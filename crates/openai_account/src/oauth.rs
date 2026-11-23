use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures::FutureExt as _;
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::status::{Access, Account, Status, parse_models};
use crate::{ChatGptBackend, Login, Secrets, SignedOut};

/// The client id that starts a first-time registration. Never saved or used to exchange.
const DYNAMIC_CLIENT: &str = "dynamic_agent_client";

/// Identity scopes, then the scopes that let the app spend the ChatGPT plan.
const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";

/// The scope that grants ChatGPT plan usage; a valid ID token alone doesn't.
const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";

/// Renew the access token when less than this is left, so a review starts with most of
/// the hour.
const RENEW_BEFORE: u64 = 15 * 60;

/// How long a sign-in waits for the browser.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(10 * 60);

const HOST_KEY: &str = "chatgpt-host-id";
const REGISTRATION_KEY: &str = "chatgpt-registration";
const CREDENTIALS_KEY: &str = "chatgpt-credentials";

/// Where Sign in with ChatGPT talks to, and how the app names itself.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SiwcConfig {
    /// The OpenAI issuer, `https://auth.openai.com`.
    pub issuer: String,
    /// The Responses API base, `https://api.openai.com/v1`, also the token's resource.
    pub api_base: String,
    /// The app's name, sent as `agent_name_hint` on first registration.
    pub app_name: String,
    /// The loopback port tried first for the browser's callback.
    pub callback_port: u16,
}

impl Default for SiwcConfig {
    fn default() -> Self {
        Self {
            issuer: "https://auth.openai.com".into(),
            api_base: "https://api.openai.com/v1".into(),
            app_name: "Switchfold".into(),
            callback_port: 1455,
        }
    }
}

impl SiwcConfig {
    /// The same flow against another server, for tests.
    pub fn local(issuer: impl Into<String>, api_base: impl Into<String>) -> Self {
        Self {
            issuer: issuer.into(),
            api_base: api_base.into(),
            callback_port: 0,
            ..Self::default()
        }
    }
}

/// The registration a sign-in created: kept after sign-out so the next sign-in reuses
/// the issued client id for the same account.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Registration {
    client_id: String,
    subject: String,
    email: Option<String>,
}

/// The tokens of the signed-in account.
#[derive(Clone, Serialize, Deserialize)]
struct Credentials {
    client_id: String,
    subject: String,
    email: Option<String>,
    id_token: String,
    access_token: String,
    refresh_token: Option<String>,
    /// Unix seconds.
    expires_at: u64,
    scopes: Vec<String>,
}

impl Credentials {
    fn plan_enabled(&self) -> bool {
        self.scopes.iter().any(|scope| scope == PLAN_SCOPE)
    }

    fn access(&self) -> Option<Access> {
        self.plan_enabled()
            .then(|| Access::new(self.access_token.clone(), self.expires_at))
    }
}

/// Sign in with ChatGPT for an open-source app, as OpenAI documents it at
/// developers.openai.com/siwc/token-sharing-open-source: dynamic client registration,
/// PKCE over a loopback callback, an ID token checked against OpenAI's keys, and
/// refresh-token renewal. Records live in `secrets`.
#[derive(Clone)]
pub struct SignInWithChatGpt {
    config: SiwcConfig,
    secrets: Arc<dyn Secrets>,
    http: ureq::Agent,
    /// For streamed answers, which outlast `http`'s overall timeout.
    streaming: ureq::Agent,
    /// Refresh tokens rotate, so two renewals must not race.
    renewing: Arc<Mutex<()>>,
}

impl SignInWithChatGpt {
    /// Signs in with `config`, keeping records in `secrets`.
    pub fn new(config: SiwcConfig, secrets: Arc<dyn Secrets>) -> Self {
        let http = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .into();
        Self {
            config,
            secrets,
            http,
            streaming: crate::responses::streaming_agent(),
            renewing: Arc::default(),
        }
    }

    fn read<T: for<'de> Deserialize<'de>>(&self, key: &str) -> Result<Option<T>, String> {
        match self.secrets.get(key)? {
            Some(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|error| format!("A saved ChatGPT record is damaged: {error}")),
            None => Ok(None),
        }
    }

    fn write<T: Serialize>(&self, key: &str, value: &T) -> Result<(), String> {
        let text = serde_json::to_string(value).map_err(|error| error.to_string())?;
        self.secrets.set(key, &text)
    }

    /// This Mac's stable, opaque host id, made once before the first sign-in.
    fn host_id(&self) -> Result<String, String> {
        if let Some(id) = self.secrets.get(HOST_KEY)? {
            return Ok(id);
        }
        let id = format!("urn:uuid:{}", uuid_v4()?);
        self.secrets.set(HOST_KEY, &id)?;
        Ok(id)
    }

    /// The signed-in credentials, renewed first when they are about to expire.
    fn current(&self) -> Result<Option<Credentials>, String> {
        let _renewing = self.renewing.lock().map_err(|error| error.to_string())?;
        let Some(credentials) = self.read::<Credentials>(CREDENTIALS_KEY)? else {
            return Ok(None);
        };
        if credentials.expires_at > now() + RENEW_BEFORE {
            return Ok(Some(credentials));
        }
        self.renew(credentials).map(Some)
    }

    fn renew(&self, credentials: Credentials) -> Result<Credentials, String> {
        let Some(refresh_token) = credentials.refresh_token.clone() else {
            self.secrets.delete(CREDENTIALS_KEY)?;
            return Err(
                "The ChatGPT sign-in expired. Continue with ChatGPT to sign in again.".into(),
            );
        };
        let (status, body) = self.post_form(
            &self.endpoint("/api/accounts/oauth/token"),
            &[
                ("grant_type", "refresh_token"),
                ("client_id", &credentials.client_id),
                ("refresh_token", &refresh_token),
                ("resource", &self.config.api_base),
            ],
        )?;
        if status != 200 {
            let code = error_code(&body);
            let terminal = [
                "invalid_grant",
                "invalid_refresh_token",
                "token_expired",
                "refresh_token_expired",
                "refresh_token_invalidated",
                "refresh_token_reused",
            ];
            if terminal.contains(&code.as_str()) {
                self.secrets.delete(CREDENTIALS_KEY)?;
                return Err(
                    "The ChatGPT session ended. Continue with ChatGPT to sign in again.".into(),
                );
            }
            if code == "invalid_client" {
                return Err("ChatGPT no longer accepts Switchfold’s registration. Sign out and continue with ChatGPT again.".into());
            }
            return Err(format!(
                "Couldn’t renew the ChatGPT sign-in (HTTP {status}): {}",
                error_message(&body)
            ));
        }
        let tokens = TokenResponse::parse(&body)?;
        let renewed = Credentials {
            access_token: tokens.access_token,
            refresh_token: tokens.refresh_token.or(credentials.refresh_token),
            expires_at: now() + tokens.expires_in,
            scopes: tokens.scopes.unwrap_or(credentials.scopes),
            id_token: tokens.id_token.unwrap_or(credentials.id_token),
            ..credentials
        };
        self.write(CREDENTIALS_KEY, &renewed)?;
        Ok(renewed)
    }

    fn endpoint(&self, path: &str) -> String {
        format!("{}{path}", self.config.issuer.trim_end_matches('/'))
    }

    fn post_form(&self, url: &str, form: &[(&str, &str)]) -> Result<(u16, String), String> {
        let mut response = self
            .http
            .post(url)
            .send_form(form.iter().copied())
            .map_err(|error| format!("Couldn’t reach OpenAI: {error}"))?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .read_to_string()
            .map_err(|error| format!("Couldn’t read OpenAI’s answer: {error}"))?;
        Ok((status, body))
    }

    fn get(&self, url: &str, bearer: Option<&str>) -> Result<(u16, String), String> {
        let mut request = self.http.get(url);
        if let Some(token) = bearer {
            request = request.header("Authorization", &format!("Bearer {token}"));
        }
        let mut response = request
            .call()
            .map_err(|error| format!("Couldn’t reach OpenAI: {error}"))?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .read_to_string()
            .map_err(|error| format!("Couldn’t read OpenAI’s answer: {error}"))?;
        Ok((status, body))
    }

    fn discovery(&self) -> Result<Value, String> {
        let (status, body) = self.get(&self.endpoint("/.well-known/openid-configuration"), None)?;
        if status != 200 {
            return Err(format!(
                "OpenAI’s sign-in configuration answered HTTP {status}."
            ));
        }
        serde_json::from_str(&body).map_err(|error| error.to_string())
    }

    /// Checks the ID token's signature against OpenAI's published keys, then its issuer,
    /// audience, expiry and nonce. Returns the subject and email.
    fn validate_id_token(
        &self,
        token: &str,
        client_id: &str,
        nonce: &str,
    ) -> Result<(String, Option<String>), String> {
        let invalid = |why: &str| format!("ChatGPT’s ID token didn’t check out: {why}.");
        let mut parts = token.split('.');
        let (Some(header), Some(payload), Some(signature), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(invalid("it isn’t a JWT"));
        };
        let decode = |part: &str| {
            URL_SAFE_NO_PAD
                .decode(part)
                .map_err(|_| invalid("bad base64"))
        };
        let header: Value =
            serde_json::from_slice(&decode(header)?).map_err(|_| invalid("bad header"))?;
        let claims: Value =
            serde_json::from_slice(&decode(payload)?).map_err(|_| invalid("bad claims"))?;
        let signature = decode(signature)?;
        if header["alg"] != "RS256" {
            return Err(invalid("it isn’t signed with RS256"));
        }
        let jwks_uri = self.discovery()?["jwks_uri"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| invalid("OpenAI published no keys"))?;
        let (status, body) = self.get(&jwks_uri, None)?;
        if status != 200 {
            return Err(invalid("OpenAI’s keys didn’t load"));
        }
        let jwks: Value = serde_json::from_str(&body).map_err(|_| invalid("bad key set"))?;
        let kid = header["kid"].as_str();
        let signed = &token[..token.rfind('.').unwrap_or(0)];
        let verified = jwks["keys"].as_array().into_iter().flatten().any(|key| {
            let same_key = kid.is_none() || key["kid"].as_str() == kid;
            let (Some(n), Some(e)) = (key["n"].as_str(), key["e"].as_str()) else {
                return false;
            };
            let (Ok(n), Ok(e)) = (URL_SAFE_NO_PAD.decode(n), URL_SAFE_NO_PAD.decode(e)) else {
                return false;
            };
            same_key
                && key["kty"] == "RSA"
                && ring::signature::RsaPublicKeyComponents { n: &n, e: &e }
                    .verify(
                        &ring::signature::RSA_PKCS1_2048_8192_SHA256,
                        signed.as_bytes(),
                        &signature,
                    )
                    .is_ok()
        });
        if !verified {
            return Err(invalid("its signature doesn’t match OpenAI’s keys"));
        }
        if claims["iss"].as_str() != Some(self.config.issuer.trim_end_matches('/')) {
            return Err(invalid("another issuer signed it"));
        }
        let audience_matches = match &claims["aud"] {
            Value::String(aud) => aud == client_id,
            Value::Array(auds) => auds.iter().any(|aud| aud == client_id),
            _ => false,
        };
        if !audience_matches {
            return Err(invalid("it was issued to another client"));
        }
        if claims["exp"].as_u64().is_none_or(|exp| exp + 60 < now()) {
            return Err(invalid("it has expired"));
        }
        if claims["nonce"].as_str() != Some(nonce) {
            return Err(invalid("it belongs to another sign-in attempt"));
        }
        let subject = claims["sub"]
            .as_str()
            .filter(|sub| !sub.is_empty())
            .ok_or_else(|| invalid("it names no account"))?
            .to_string();
        Ok((subject, claims["email"].as_str().map(str::to_string)))
    }

    fn models(&self, access_token: &str) -> Result<Vec<crate::Model>, String> {
        let (status, body) = self.get(
            &format!("{}/models", self.config.api_base.trim_end_matches('/')),
            Some(access_token),
        )?;
        if status != 200 {
            return Err(format!(
                "Couldn’t list the ChatGPT plan’s models (HTTP {status}): {}",
                error_message(&body)
            ));
        }
        let body: Value = serde_json::from_str(&body).map_err(|error| error.to_string())?;
        Ok(parse_models(&body))
    }

    fn read_status(&self) -> Result<Status, String> {
        let Some(credentials) = self.current()? else {
            return Ok(Status::default());
        };
        let models = match credentials.access() {
            Some(access) => self.models(access.token())?,
            None => Vec::new(),
        };
        Ok(Status {
            account: Some(Account {
                email: credentials.email.clone(),
                subject: credentials.subject.clone(),
            }),
            plan_enabled: credentials.plan_enabled(),
            access: credentials.access(),
            models,
        })
    }

    fn begin(&self, enable_plan: bool) -> Result<Login, String> {
        let host_id = self.host_id()?;
        let registration = self.read::<Registration>(REGISTRATION_KEY)?;
        let retained = self.read::<Credentials>(CREDENTIALS_KEY)?;
        let listener = TcpListener::bind(("127.0.0.1", self.config.callback_port))
            .or_else(|_| TcpListener::bind(("127.0.0.1", 0)))
            .map_err(|error| format!("Couldn’t open the sign-in callback: {error}"))?;
        let port = listener
            .local_addr()
            .map_err(|error| error.to_string())?
            .port();
        let redirect_uri = format!("http://127.0.0.1:{port}/auth/callback");
        let state = random_token()?;
        let nonce = random_token()?;
        let verifier = random_token()?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let mut params: Vec<(&str, String)> = Vec::new();
        match &registration {
            Some(registration) => {
                params.push(("client_id", registration.client_id.clone()));
                if let Some(credentials) = &retained {
                    params.push(("id_token_hint", credentials.id_token.clone()));
                }
                if let Some(email) = &registration.email {
                    params.push(("login_hint", email.clone()));
                }
            }
            None => {
                params.push(("client_id", DYNAMIC_CLIENT.into()));
                params.push(("agent_name_hint", self.config.app_name.clone()));
            }
        }
        params.extend([
            ("ext_agent_host_id", host_id),
            ("response_type", "code".into()),
            ("redirect_uri", redirect_uri.clone()),
            ("scope", SCOPES.into()),
            ("resource", self.config.api_base.clone()),
            ("state", state.clone()),
            ("nonce", nonce.clone()),
            ("code_challenge_method", "S256".into()),
            ("code_challenge", challenge),
        ]);
        if enable_plan {
            params.push(("prompt", "consent".into()));
        }
        let query: Vec<String> = params
            .iter()
            .map(|(key, value)| format!("{key}={}", encode(value)))
            .collect();
        let auth_url = format!(
            "{}?{}",
            self.endpoint("/api/accounts/authorize"),
            query.join("&")
        );
        let pending = Pending {
            registration,
            redirect_uri,
            state,
            nonce,
            verifier,
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let guard = CancelOnDrop(cancelled.clone());
        let this = self.clone();
        let finished = async move {
            let _guard = guard;
            smol::unblock(move || this.finish(listener, pending, &cancelled)).await
        }
        .boxed();
        Ok(Login { auth_url, finished })
    }

    /// Waits for the browser's callback, exchanges its code and saves the account.
    fn finish(
        &self,
        listener: TcpListener,
        pending: Pending,
        cancelled: &AtomicBool,
    ) -> Result<(), String> {
        let query = wait_for_callback(&listener, cancelled)?;
        if query.get("state").map(String::as_str) != Some(pending.state.as_str()) {
            return Err("The browser answered a different sign-in attempt. Try again.".into());
        }
        if let Some(error) = query.get("error") {
            return Err(if error == "access_denied" {
                "ChatGPT sign-in was declined in the browser.".to_string()
            } else {
                format!(
                    "ChatGPT sign-in failed: {error}{}",
                    query
                        .get("error_description")
                        .map(|why| format!(" ({why})"))
                        .unwrap_or_default()
                )
            });
        }
        let returned = query
            .get("client_id")
            .filter(|id| id.as_str() != DYNAMIC_CLIENT);
        let client_id = match (&pending.registration, returned) {
            (Some(saved), Some(returned)) if *returned != saved.client_id => {
                return Err("ChatGPT answered for a different registration. Try again.".into());
            }
            (Some(saved), _) => saved.client_id.clone(),
            (None, Some(returned)) => returned.clone(),
            (None, None) => {
                return Err(
                    "ChatGPT didn’t return a client id, so registration is incomplete. Try again."
                        .into(),
                );
            }
        };
        let code = query
            .get("code")
            .ok_or("ChatGPT’s answer had no authorization code.")?;
        let (status, body) = self.post_form(
            &self.endpoint("/api/accounts/oauth/token"),
            &[
                ("grant_type", "authorization_code"),
                ("client_id", &client_id),
                ("code", code),
                ("code_verifier", &pending.verifier),
                ("redirect_uri", &pending.redirect_uri),
                ("resource", &self.config.api_base),
            ],
        )?;
        if status != 200 {
            return Err(if error_code(&body) == "invalid_grant" {
                "The sign-in code expired or was already used. Try again.".to_string()
            } else {
                format!(
                    "ChatGPT refused the sign-in (HTTP {status}): {}",
                    error_message(&body)
                )
            });
        }
        let tokens = TokenResponse::parse(&body)?;
        let id_token = tokens.id_token.ok_or("ChatGPT returned no ID token.")?;
        let (subject, email) = self.validate_id_token(&id_token, &client_id, &pending.nonce)?;
        if let Some(saved) = &pending.registration
            && saved.subject != subject
        {
            return Err(
                "That is a different ChatGPT account from the one this registration belongs to."
                    .into(),
            );
        }
        self.write(
            REGISTRATION_KEY,
            &Registration {
                client_id: client_id.clone(),
                subject: subject.clone(),
                email: email.clone(),
            },
        )?;
        self.write(
            CREDENTIALS_KEY,
            &Credentials {
                client_id,
                subject,
                email,
                id_token,
                access_token: tokens.access_token,
                refresh_token: tokens.refresh_token,
                expires_at: now() + tokens.expires_in,
                scopes: tokens.scopes.unwrap_or_default(),
            },
        )
    }

    fn end(&self) -> Result<SignedOut, String> {
        let _renewing = self.renewing.lock().map_err(|error| error.to_string())?;
        let Some(credentials) = self.read::<Credentials>(CREDENTIALS_KEY)? else {
            return Ok(SignedOut { revoked: true });
        };
        let mut revoked = false;
        if let Some(refresh_token) = &credentials.refresh_token
            && let Ok(endpoint) = self.discovery().and_then(|config| {
                config["revocation_endpoint"]
                    .as_str()
                    .map(str::to_string)
                    .ok_or_else(|| "no revocation endpoint".to_string())
            })
        {
            for attempt in 0..3 {
                match self.post_form(
                    &endpoint,
                    &[
                        ("token", refresh_token),
                        ("token_type_hint", "refresh_token"),
                        ("client_id", &credentials.client_id),
                    ],
                ) {
                    Ok((200, _)) => {
                        revoked = true;
                        break;
                    }
                    Ok((status, _)) if status < 500 => break,
                    _ => std::thread::sleep(Duration::from_millis(500 << attempt)),
                }
            }
        }
        self.secrets.delete(CREDENTIALS_KEY)?;
        Ok(SignedOut { revoked })
    }
}

impl ChatGptBackend for SignInWithChatGpt {
    fn status(&self) -> BoxFuture<'static, Result<Status, String>> {
        let this = self.clone();
        smol::unblock(move || this.read_status()).boxed()
    }

    fn access(&self) -> BoxFuture<'static, Result<Option<Access>, String>> {
        let this = self.clone();
        smol::unblock(move || Ok(this.current()?.and_then(|c| c.access()))).boxed()
    }

    fn start_login(&self, enable_plan: bool) -> BoxFuture<'static, Result<Login, String>> {
        let this = self.clone();
        smol::unblock(move || this.begin(enable_plan)).boxed()
    }

    fn sign_out(&self) -> BoxFuture<'static, Result<SignedOut, String>> {
        let this = self.clone();
        smol::unblock(move || this.end()).boxed()
    }

    fn api_base(&self) -> String {
        self.config.api_base.clone()
    }

    fn respond(
        &self,
        request: crate::ResponseRequest,
    ) -> BoxFuture<'static, Result<String, crate::RespondError>> {
        let this = self.clone();
        smol::unblock(move || {
            let access = this
                .current()
                .map_err(crate::RespondError::Other)?
                .and_then(|credentials| credentials.access())
                .ok_or(crate::RespondError::SignedOut)?;
            crate::responses::respond(
                &this.streaming,
                &this.config.api_base,
                access.token(),
                &request,
            )
        })
        .boxed()
    }
}

/// What a sign-in attempt must remember until the browser comes back.
struct Pending {
    registration: Option<Registration>,
    redirect_uri: String,
    state: String,
    nonce: String,
    verifier: String,
}

/// Tells the callback listener to give up once the sign-in is dropped.
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// The token endpoint's answer.
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    id_token: Option<String>,
    expires_in: u64,
    scopes: Option<Vec<String>>,
}

impl TokenResponse {
    fn parse(body: &str) -> Result<Self, String> {
        let value: Value = serde_json::from_str(body)
            .map_err(|_| "ChatGPT’s token answer wasn’t JSON.".to_string())?;
        let text = |key: &str| value[key].as_str().map(str::to_string);
        Ok(Self {
            access_token: text("access_token").ok_or("ChatGPT returned no access token.")?,
            refresh_token: text("refresh_token"),
            id_token: text("id_token"),
            expires_in: value["expires_in"].as_u64().unwrap_or(3600),
            scopes: text("scope")
                .map(|scope| scope.split_whitespace().map(str::to_string).collect()),
        })
    }
}

/// Accepts connections on `listener` until one is the `/auth/callback` request, answers
/// it with a page the user can close, and returns its query.
fn wait_for_callback(
    listener: &TcpListener,
    cancelled: &AtomicBool,
) -> Result<HashMap<String, String>, String> {
    listener
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    let deadline = Instant::now() + SIGN_IN_TIMEOUT;
    loop {
        if cancelled.load(Ordering::SeqCst) {
            return Err("The sign-in was cancelled.".into());
        }
        if Instant::now() > deadline {
            return Err("The browser didn’t come back within 10 minutes. Try again.".into());
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(query) = answer_callback(stream) {
                    return Ok(query);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(format!("The sign-in callback failed: {error}")),
        }
    }
}

/// Reads one request; for `GET /auth/callback?…` answers with a closing page and returns
/// the query, for anything else answers 404.
fn answer_callback(mut stream: TcpStream) -> Option<HashMap<String, String>> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut request = Vec::new();
    let mut buffer = [0u8; 2048];
    while !request.windows(4).any(|window| window == b"\r\n\r\n") && request.len() < 16 * 1024 {
        let read = stream.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        request.extend_from_slice(&buffer[..read]);
    }
    let request = String::from_utf8_lossy(&request);
    let target = request
        .lines()
        .next()?
        .split_whitespace()
        .nth(1)?
        .to_string();
    let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    if path != "/auth/callback" {
        stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .ok();
        return None;
    }
    let page = "<!doctype html><meta charset=utf-8><title>Switchfold</title><body style=\"font:16px -apple-system,sans-serif;margin:4em\">You can close this tab and return to Switchfold.</body>";
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
    stream.write_all(response.as_bytes()).ok();
    Some(parse_query(query))
}

fn parse_query(query: &str) -> HashMap<String, String> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(key), decode(value))
        })
        .collect()
}

/// Percent-encodes everything outside RFC 3986's unreserved characters.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (byte as char).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut ix = 0;
    while ix < bytes.len() {
        match bytes[ix] {
            b'+' => out.push(b' '),
            b'%' if ix + 2 < bytes.len() => match u8::from_str_radix(&text[ix + 1..ix + 3], 16) {
                Ok(byte) => {
                    out.push(byte);
                    ix += 2;
                }
                Err(_) => out.push(b'%'),
            },
            other => out.push(other),
        }
        ix += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 32 random bytes, base64url without padding: for state, nonce and the PKCE verifier.
fn random_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| error.to_string())?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn uuid_v4() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|error| error.to_string())?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    ))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}

/// The machine-readable code in an OAuth or API error body.
fn error_code(body: &str) -> String {
    let value: Value = serde_json::from_str(body).unwrap_or_default();
    value["error"]["code"]
        .as_str()
        .or_else(|| value["error"].as_str())
        .or_else(|| value["code"].as_str())
        .unwrap_or_default()
        .to_string()
}

/// The human message in an error body, whatever shape it takes.
fn error_message(body: &str) -> String {
    let value: Value = serde_json::from_str(body).unwrap_or_default();
    value["error"]["message"]
        .as_str()
        .or_else(|| value["error_description"].as_str())
        .or_else(|| value["detail"].as_str())
        .or_else(|| value["error"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| body.chars().take(200).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_round_trip_through_encoding() {
        let encoded = encode("http://127.0.0.1:1455/auth/callback a+b");
        assert_eq!(
            encoded,
            "http%3A%2F%2F127.0.0.1%3A1455%2Fauth%2Fcallback%20a%2Bb"
        );
        let query = parse_query(&format!("redirect={encoded}&state=x%2By&plus=a+b&bad=%G1"));
        assert_eq!(query["redirect"], "http://127.0.0.1:1455/auth/callback a+b");
        assert_eq!(query["state"], "x+y");
        assert_eq!(query["plus"], "a b");
        assert_eq!(query["bad"], "%G1");
    }

    #[test]
    fn host_ids_are_version_4_uuids() {
        let id = uuid_v4().unwrap();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
        assert!(matches!(&id[19..20], "8" | "9" | "a" | "b"));
    }

    #[test]
    fn error_bodies_read_as_their_code_and_message() {
        assert_eq!(error_code(r#"{"error":"invalid_grant"}"#), "invalid_grant");
        assert_eq!(
            error_code(r#"{"error":{"code":"subscription_sharing_usage_limit_exceeded"}}"#),
            "subscription_sharing_usage_limit_exceeded"
        );
        assert_eq!(error_message(r#"{"detail":"not enabled"}"#), "not enabled");
    }
}
