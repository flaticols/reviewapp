//! Signs in, renews, signs out and signs in again against a stand-in for OpenAI's
//! sign-in and models endpoints, over real HTTP and a real loopback callback.

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use openai_account::{ChatGptBackend as _, FileSecrets, SignInWithChatGpt, SiwcConfig};
use sha2::{Digest as _, Sha256};

const CLIENT_ID: &str = "oaiapp_test";

/// What the stand-in server remembers between requests.
#[derive(Default)]
struct Fake {
    base: String,
    /// Authorization codes: code → (PKCE challenge, nonce).
    codes: HashMap<String, (String, String)>,
    refresh_token: String,
    issued: u32,
    revoked: Vec<String>,
    /// Sign ID tokens with a key the JWKS doesn't publish.
    forge: bool,
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn sign_jwt(claims: serde_json::Value, forge: bool) -> String {
    let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256","kid":"test","typ":"JWT"}"#);
    let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
    let message = format!("{header}.{payload}");
    let key = ring::signature::RsaKeyPair::from_pkcs8(include_bytes!("fixtures/test-only-rsa.pk8"))
        .expect("the test key loads");
    let mut signature = vec![0; key.public().modulus_len()];
    key.sign(
        &ring::signature::RSA_PKCS1_SHA256,
        &ring::rand::SystemRandom::new(),
        message.as_bytes(),
        &mut signature,
    )
    .unwrap();
    if forge {
        signature[0] ^= 0xff;
    }
    format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature))
}

fn modulus() -> Vec<u8> {
    let hex = include_str!("fixtures/test-only-rsa.modulus.hex").trim();
    (0..hex.len())
        .step_by(2)
        .map(|ix| u8::from_str_radix(&hex[ix..ix + 2], 16).unwrap())
        .collect()
}

fn form(body: &str) -> HashMap<String, String> {
    url_query(body)
}

fn url_query(query: &str) -> HashMap<String, String> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (unescape(key), unescape(value))
        })
        .collect()
}

fn unescape(text: &str) -> String {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut ix = 0;
    while ix < bytes.len() {
        match bytes[ix] {
            b'+' => out.push(b' '),
            b'%' => {
                out.push(u8::from_str_radix(&text[ix + 1..ix + 3], 16).unwrap());
                ix += 2;
            }
            other => out.push(other),
        }
        ix += 1;
    }
    String::from_utf8(out).unwrap()
}

fn respond(stream: &mut TcpStream, status: u16, body: &str) {
    let reason = if status == 200 { "OK" } else { "Error" };
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}

fn serve(fake: Arc<Mutex<Fake>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    fake.lock().unwrap().base = base.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let fake = fake.clone();
            std::thread::spawn(move || handle(&mut stream, &fake));
        }
    });
    base
}

fn handle(stream: &mut TcpStream, fake: &Mutex<Fake>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let mut length = 0;
    let mut bearer = None;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let (name, value) = header.split_once(':').unwrap();
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.trim().parse().unwrap(),
            "authorization" => bearer = value.trim().strip_prefix("Bearer ").map(str::to_string),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let body = String::from_utf8(body).unwrap();
    let mut fake = fake.lock().unwrap();
    let base = fake.base.clone();
    match (method, target) {
        ("GET", "/.well-known/openid-configuration") => respond(
            stream,
            200,
            &serde_json::json!({
                "issuer": base,
                "jwks_uri": format!("{base}/jwks"),
                "revocation_endpoint": format!("{base}/revoke"),
            })
            .to_string(),
        ),
        ("GET", "/jwks") => respond(
            stream,
            200,
            &serde_json::json!({ "keys": [{
                "kty": "RSA", "kid": "test", "alg": "RS256",
                "n": URL_SAFE_NO_PAD.encode(modulus()), "e": "AQAB",
            }]})
            .to_string(),
        ),
        ("POST", "/api/accounts/oauth/token") => {
            let form = form(&body);
            let grant = form["grant_type"].as_str();
            let tokens = |fake: &mut Fake, id_token: Option<String>| {
                fake.issued += 1;
                fake.refresh_token = format!("refresh-{}", fake.issued);
                let mut answer = serde_json::json!({
                    "access_token": format!("access-{}", fake.issued),
                    "refresh_token": fake.refresh_token,
                    "token_type": "Bearer",
                    "expires_in": 3600,
                    "scope": "chatgpt.tokens.use.direct email offline_access openid profile resource.invoke",
                });
                if let Some(id_token) = id_token {
                    answer["id_token"] = id_token.into();
                }
                answer.to_string()
            };
            match grant {
                "authorization_code" => {
                    let Some((challenge, nonce)) = fake.codes.remove(&form["code"]) else {
                        return respond(stream, 400, r#"{"error":"invalid_grant"}"#);
                    };
                    let verified = URL_SAFE_NO_PAD
                        .encode(Sha256::digest(form["code_verifier"].as_bytes()))
                        == challenge;
                    if !verified
                        || form["client_id"] != CLIENT_ID
                        || form["resource"] != format!("{base}/v1")
                    {
                        return respond(stream, 400, r#"{"error":"invalid_request"}"#);
                    }
                    let id_token = sign_jwt(
                        serde_json::json!({
                            "iss": base, "aud": CLIENT_ID, "sub": "user-1",
                            "email": "reviewer@example.com", "nonce": nonce,
                            "exp": now() + 3600, "iat": now(),
                        }),
                        fake.forge,
                    );
                    let answer = tokens(&mut fake, Some(id_token));
                    respond(stream, 200, &answer)
                }
                "refresh_token"
                    if form["refresh_token"] == fake.refresh_token
                        && form["client_id"] == CLIENT_ID =>
                {
                    let answer = tokens(&mut fake, None);
                    respond(stream, 200, &answer)
                }
                _ => respond(stream, 400, r#"{"error":"invalid_grant"}"#),
            }
        }
        ("POST", "/revoke") => {
            fake.revoked.push(form(&body)["token"].clone());
            respond(stream, 200, "")
        }
        ("GET", "/v1/models") if bearer.is_some_and(|token| token.starts_with("access-")) => {
            respond(
                stream,
                200,
                r#"{"models":[
                {"slug":"gpt-6.2-sol","display_name":"GPT-6.2-Sol","visibility":"list",
                 "default_reasoning_level":"medium",
                 "supported_reasoning_levels":[{"effort":"low"},{"effort":"medium"},{"effort":"high"}]},
                {"slug":"hidden","display_name":"Hidden","visibility":"hide"}
            ]}"#,
            )
        }
        _ => respond(stream, 404, "{}"),
    }
}

/// Plays the browser: reads the authorize URL, registers its code with the server, and
/// follows the redirect back to the app's loopback callback.
fn browse(auth_url: &str, fake: &Mutex<Fake>, client_id: Option<&str>) -> HashMap<String, String> {
    let params = url_query(auth_url.split_once('?').unwrap().1);
    fake.lock().unwrap().codes.insert(
        "code-1".into(),
        (params["code_challenge"].clone(), params["nonce"].clone()),
    );
    let redirect = params["redirect_uri"].clone();
    let state = params["state"].clone();
    let client = client_id
        .map(|id| format!("&client_id={id}"))
        .unwrap_or_default();
    std::thread::spawn(move || {
        let address = redirect
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap()
            .to_string();
        let mut stream = TcpStream::connect(address).unwrap();
        write!(
            stream,
            "GET /auth/callback?code=code-1&state={state}{client}&scope=openid HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"
        )
        .unwrap();
        let mut page = String::new();
        stream.read_to_string(&mut page).ok();
        assert!(
            page.contains("close this tab"),
            "the browser lands on a closing page"
        );
    });
    params
}

fn backend(name: &str) -> (SignInWithChatGpt, Arc<Mutex<Fake>>, std::path::PathBuf) {
    let fake = Arc::new(Mutex::new(Fake::default()));
    let base = serve(fake.clone());
    let dir = std::env::temp_dir().join(format!("siwc-{name}-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let backend = SignInWithChatGpt::new(
        SiwcConfig::local(base.clone(), format!("{base}/v1")),
        Arc::new(FileSecrets::new(&dir)),
    );
    (backend, fake, dir)
}

#[test]
fn signing_in_registers_renews_signs_out_and_reuses_the_registration() {
    let (backend, fake, dir) = backend("flow");
    let before = smol::block_on(backend.status()).unwrap();
    assert_eq!(before.account, None, "signed out at first");

    let login = smol::block_on(backend.start_login(false)).unwrap();
    let first = browse(&login.auth_url, &fake, Some(CLIENT_ID));
    assert_eq!(
        first["client_id"], "dynamic_agent_client",
        "a first sign-in registers"
    );
    assert_eq!(first["agent_name_hint"], "Switchfold");
    assert!(first["ext_agent_host_id"].starts_with("urn:uuid:"));
    assert!(
        first["scope"]
            .split(' ')
            .any(|scope| scope == "chatgpt.tokens.use.direct")
    );
    assert_eq!(first["code_challenge_method"], "S256");
    assert!(first["redirect_uri"].ends_with("/auth/callback"));
    smol::block_on(login.finished).expect("the callback signs in");

    let status = smol::block_on(backend.status()).unwrap();
    let account = status.account.clone().expect("signed in");
    assert_eq!(account.email.as_deref(), Some("reviewer@example.com"));
    assert_eq!(account.subject, "user-1");
    assert!(status.plan_enabled);
    assert_eq!(status.access.as_ref().map(|a| a.token()), Some("access-1"));
    assert_eq!(
        status
            .models
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["gpt-6.2-sol"],
        "only listed models show"
    );

    let record = dir.join("chatgpt-credentials");
    let mut credentials: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&record).unwrap()).unwrap();
    credentials["expires_at"] = (now() + 60).into();
    std::fs::write(&record, credentials.to_string()).unwrap();
    let renewed = smol::block_on(backend.access()).unwrap().expect("a token");
    assert_eq!(
        renewed.token(),
        "access-2",
        "a token about to expire is renewed"
    );

    let out = smol::block_on(backend.sign_out()).unwrap();
    assert!(out.revoked, "the server confirmed revocation");
    assert_eq!(
        fake.lock().unwrap().revoked,
        ["refresh-2"],
        "the latest refresh token is revoked"
    );
    assert_eq!(smol::block_on(backend.status()).unwrap().account, None);

    let again = smol::block_on(backend.start_login(false)).unwrap();
    let second = browse(&again.auth_url, &fake, None);
    assert_eq!(
        second["client_id"], CLIENT_ID,
        "the issued client id is reused"
    );
    assert!(!second.contains_key("agent_name_hint"));
    assert_eq!(second["login_hint"], "reviewer@example.com");
    assert_eq!(
        second["ext_agent_host_id"], first["ext_agent_host_id"],
        "the host keeps its id"
    );
    smol::block_on(again.finished)
        .expect("signing in again works without a client id in the callback");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn an_id_token_not_signed_by_the_published_key_is_refused() {
    let (backend, fake, dir) = backend("forged");
    fake.lock().unwrap().forge = true;
    let login = smol::block_on(backend.start_login(false)).unwrap();
    browse(&login.auth_url, &fake, Some(CLIENT_ID));
    let error = smol::block_on(login.finished).expect_err("a forged token signs nobody in");
    assert!(error.contains("signature"), "{error}");
    assert_eq!(smol::block_on(backend.status()).unwrap().account, None);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_callback_for_another_attempt_is_refused() {
    let (backend, fake, dir) = backend("state");
    let login = smol::block_on(backend.start_login(false)).unwrap();
    let params = url_query(login.auth_url.split_once('?').unwrap().1);
    let _ = fake;
    let address = params["redirect_uri"]
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap()
        .to_string();
    std::thread::spawn(move || {
        let mut stream = TcpStream::connect(address).unwrap();
        write!(stream, "GET /auth/callback?code=code-1&state=someone-else&client_id={CLIENT_ID} HTTP/1.1\r\n\r\n").unwrap();
        let mut page = String::new();
        stream.read_to_string(&mut page).ok();
    });
    let error = smol::block_on(login.finished).expect_err("the state must match");
    assert!(error.contains("different sign-in attempt"), "{error}");
    std::fs::remove_dir_all(dir).ok();
}
