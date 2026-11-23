//! Streams answers from a stand-in Responses API over real HTTP, with a saved sign-in.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use openai_account::{
    ChatGptBackend as _, FileSecrets, RespondError, ResponseRequest, SignInWithChatGpt, SiwcConfig,
};

/// Requests the stand-in received: the Authorization header and the JSON body.
type Seen = Arc<Mutex<Vec<(String, serde_json::Value)>>>;

/// Serves `/v1/responses`: the request's input picks the answer. Returns the base URL
/// and the requests it received.
fn serve() -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let record = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let (mut length, mut auth) = (0, String::new());
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                let header = header.trim_end().to_string();
                if header.is_empty() {
                    break;
                }
                let (name, value) = header.split_once(':').unwrap();
                match name.to_ascii_lowercase().as_str() {
                    "content-length" => length = value.trim().parse().unwrap(),
                    "authorization" => auth = value.trim().to_string(),
                    _ => {}
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            record.lock().unwrap().push((auth, body.clone()));
            let input = body["input"][0]["content"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let reply = match input.as_str() {
                "limit" => "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"error\":{\"code\":\"subscription_sharing_usage_limit_exceeded\",\"message\":\"Usage limit reached\"}}".to_string(),
                "detail" => "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"detail\":\"Direct routing is not enabled\"}".to_string(),
                "cut" => "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"half\"}\n\n".to_string(),
                "failed" => "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"type\":\"response.failed\",\"response\":{\"error\":{\"code\":\"subscription_sharing_usage_limit_exceeded\",\"message\":\"Plan limit\"}}}\n\n".to_string(),
                _ => "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\nevent: response.created\ndata: {\"type\":\"response.created\"}\n\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"{\\\"label\\\":\"}\n\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\" \\\"nit\\\"}\"}\n\ndata: {\"type\":\"response.completed\"}\n\n".to_string(),
            };
            stream.write_all(reply.as_bytes()).unwrap();
        }
    });
    (base, seen)
}

fn signed_in(base: &str, name: &str) -> (SignInWithChatGpt, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("responses-{name}-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let secrets = FileSecrets::new(&dir);
    use openai_account::Secrets as _;
    secrets
        .set(
            "chatgpt-credentials",
            &serde_json::json!({
                "client_id": "oaiapp_test", "subject": "user-1", "email": "reviewer@example.com",
                "id_token": "unused", "access_token": "access-1", "refresh_token": "refresh-1",
                "expires_at": u64::MAX / 2, "scopes": ["chatgpt.tokens.use.direct"],
            })
            .to_string(),
        )
        .unwrap();
    let backend = SignInWithChatGpt::new(
        SiwcConfig::local(base.to_string(), format!("{base}/v1")),
        Arc::new(secrets),
    );
    (backend, dir)
}

fn ask(backend: &SignInWithChatGpt, input: &str) -> Result<String, RespondError> {
    smol::block_on(
        backend.respond(
            ResponseRequest::new("gpt-6-luna", "Label the thread.", input)
                .with_effort(Some("low".into())),
        ),
    )
}

/// One real call on the reviewer's ChatGPT plan: `cargo test -p openai_account --test
/// responses -- --ignored live`. Uses the Keychain sign-in; spends plan usage. Quit
/// Switchfold first: a second process renewing the same rotating refresh token can end
/// the sign-in.
#[test]
#[ignore]
fn live_a_plan_answer_streams_to_completion() {
    let backend = SignInWithChatGpt::new(
        SiwcConfig::default(),
        Arc::new(openai_account::KeychainSecrets),
    );
    let status = smol::block_on(backend.status()).expect("the account reads");
    assert!(status.plan_enabled, "signed in with ChatGPT plan use");
    let model = status
        .models
        .iter()
        .find(|model| model.id.contains("luna"))
        .or(status.models.first())
        .expect("a model")
        .clone();
    let effort = model
        .efforts
        .iter()
        .find(|effort| effort.value == "low")
        .map(|effort| effort.value.clone());
    let answer = smol::block_on(
        backend.respond(
            ResponseRequest::new(
                &model.id,
                "Answer with a JSON object only.",
                r#"Return {"ok": true}."#,
            )
            .with_effort(effort.clone()),
        ),
    )
    .expect("the plan answers");
    println!("model {} effort {:?} answered {answer}", model.id, effort);
    assert_eq!(
        openai_account::json_object(&answer).expect("JSON")["ok"],
        true
    );
}

#[test]
fn answers_stream_through_completion_and_failures_say_why() {
    let (base, seen) = serve();
    let (backend, dir) = signed_in(&base, "stream");

    assert_eq!(
        ask(&backend, "thread").unwrap(),
        r#"{"label": "nit"}"#,
        "deltas join in order"
    );
    let (auth, body) = seen.lock().unwrap()[0].clone();
    assert_eq!(auth, "Bearer access-1");
    assert_eq!(
        (body["store"].clone(), body["stream"].clone()),
        (false.into(), true.into())
    );
    assert_eq!(body["model"], "gpt-6-luna");

    assert!(matches!(
        ask(&backend, "limit"),
        Err(RespondError::UsageLimit(_))
    ));
    assert!(
        matches!(ask(&backend, "failed"), Err(RespondError::UsageLimit(_))),
        "a limit can arrive mid-stream"
    );
    let detail = ask(&backend, "detail").unwrap_err().to_string();
    assert!(detail.contains("Direct routing is not enabled"), "{detail}");
    let cut = ask(&backend, "cut").unwrap_err().to_string();
    assert!(
        cut.contains("ended before it completed"),
        "only response.completed counts: {cut}"
    );
    std::fs::remove_dir_all(dir).ok();
}
