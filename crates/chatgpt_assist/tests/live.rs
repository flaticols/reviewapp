//! Each feature once against the reviewer's real ChatGPT plan:
//! `cargo test -p chatgpt_assist --test live -- --ignored --nocapture`. Spends 7 calls.
//! Quit Switchfold first: a second process renewing the same rotating refresh token can
//! end the sign-in.

use std::sync::{Arc, Mutex};

use chatgpt_assist::{
    Assistant, Budget, ChatGptTriage, FindingBrief, JevPrep, ReviewOption, digest_push,
    explain_check, merge_duplicates, suggest_review, summarize_pull_request,
};
use openai_account::{ChatGptBackend as _, KeychainSecrets, SignInWithChatGpt, SiwcConfig};
use triage::{
    FindingInput, FindingTriage, PullRequestInput, PullRequestRisk, ThreadInput, ThreadLabel,
    TriageError, TriageProvider,
};

struct Seen(Mutex<Vec<String>>);

impl TriageProvider for Seen {
    fn id(&self) -> &str {
        "typesafe"
    }
    fn model(&self) -> &str {
        "jev-latest"
    }
    fn triage_finding(&self, finding: &FindingInput) -> Result<FindingTriage, TriageError> {
        self.0
            .lock()
            .unwrap()
            .push(serde_json::to_string(finding).unwrap());
        Ok(FindingTriage::new(triage::Severity::Minor, 0.5, 0.5, None))
    }
    fn label_thread(&self, _: &ThreadInput) -> Result<ThreadLabel, TriageError> {
        unreachable!()
    }
    fn rate_pull_request(&self, _: &PullRequestInput) -> Result<PullRequestRisk, TriageError> {
        unreachable!()
    }
}

#[test]
#[ignore]
fn live_every_feature_answers_on_the_plan() {
    let backend = Arc::new(SignInWithChatGpt::new(
        SiwcConfig::default(),
        Arc::new(KeychainSecrets),
    ));
    let status = smol::block_on(backend.status()).expect("the account reads");
    let model = status
        .models
        .iter()
        .find(|model| model.id.contains("luna"))
        .or(status.models.first())
        .expect("a model")
        .clone();
    let budget = Arc::new(Budget::new(7));
    let assistant = Assistant::new(backend, &model.id, Some("low".into()), budget.clone());
    let finding = FindingInput::new(
        "src/session.rs",
        42,
        "The token is logged at info level, so it ends up in shared logs.",
        vec!["+    log::info!(\"session token {}\", token);".into()],
    );

    let rated = ChatGptTriage::new(assistant.clone())
        .triage_finding(&finding)
        .expect("triage");
    println!("1 triage: {rated:?}");

    let seen = Arc::new(Seen(Mutex::new(Vec::new())));
    JevPrep::new(seen.clone(), Some(assistant.clone()))
        .triage_finding(&finding)
        .expect("prep");
    let shown = seen.0.lock().unwrap()[0].clone();
    println!("2 Jev would see: {shown}");
    assert!(!shown.contains("log::info") && !shown.contains("session.rs"));

    let groups = merge_duplicates(
        &assistant,
        &[
            FindingBrief::new(
                "a",
                "Claude Code",
                "src/session.rs",
                42,
                "Session token written to logs.",
            ),
            FindingBrief::new(
                "b",
                "Codex",
                "src/session.rs",
                43,
                "Logging the token leaks credentials into logs.",
            ),
        ],
    )
    .expect("merge");
    println!("3 merged: {groups:?}");

    println!(
        "4 summary: {}",
        summarize_pull_request(
            &assistant,
            "Log session events",
            "Adds logging around session refresh.",
            &["src/session.rs".into()]
        )
        .expect("summary")
    );
    println!(
        "5 digest: {}",
        digest_push(
            &assistant,
            "Log session events",
            &["Redact token in logs".into()],
            "-    log::info!(\"session token {}\", token);\n+    log::info!(\"session refreshed\");"
        )
        .expect("digest")
    );
    println!("6 explain: {:?}", explain_check(&assistant, "ci / test", "test session::refresh ... FAILED\nthread 'session::refresh' panicked at src/session.rs:50: assertion failed: token.is_valid()").expect("explain"));
    let options = [ReviewOption::new(
        "codex",
        "Codex",
        model.efforts.is_empty().then(Vec::new).unwrap_or_else(|| {
            vec![(
                model.id.clone(),
                model.efforts.iter().map(|e| e.value.clone()).collect(),
            )]
        }),
    )];
    println!("7 suggest: {:?}", suggest_review(&assistant, &serde_json::json!({ "files": 1, "additions": 3, "deletions": 1, "paths": ["src/session.rs"] }), &options).expect("suggest"));
    assert_eq!(budget.snapshot().used, 7);
}
