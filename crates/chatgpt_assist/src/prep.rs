use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde_json::json;
use triage::{
    Comment, FindingInput, FindingTriage, PullRequestInput, PullRequestRisk, ThreadInput,
    ThreadLabel, TriageError, TriageProvider,
};

use crate::{Assistant, Priority, text};

/// Patterns removed before text leaves this Mac, with what replaces them. Order
/// matters: whole blocks and tokens go before the shorter shapes inside them.
static PATTERNS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----", "[private key]"),
        (r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{4,}", "[token]"),
        (r"\b(?:gh[pousr]_[A-Za-z0-9_]{20,}|github_pat_[A-Za-z0-9_]{20,}|sk-[A-Za-z0-9_-]{20,}|xox[abprs]-[A-Za-z0-9-]{10,}|AKIA[0-9A-Z]{16}|AIza[0-9A-Za-z_-]{35})", "[secret]"),
        (r#"(?i)\b((?:password|passwd|secret|token|api[_-]?key|client[_-]?secret|access[_-]?key)["']?\s*[:=]\s*)["']?[^\s"',;]{6,}["']?"#, "${1}[secret]"),
        (r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b", "[email]"),
        (r#"\b[a-z][a-z0-9+.-]*://[^\s)>"'\]]+"#, "[url]"),
        (r"\b(?:\d{1,3}\.){3}\d{1,3}\b", "[ip]"),
        (r"(?i)\b(?:[a-z0-9-]+\.)+(?:internal|local|corp|lan|intra|intranet)\b", "[host]"),
        (r"\b[A-Fa-f0-9]{40,}\b", "[blob]"),
        (r"\b[A-Za-z0-9+/]{48,}={0,2}", "[blob]"),
        (r"(^|[\s(])@[A-Za-z0-9][A-Za-z0-9-]{1,38}\b", "${1}@someone"),
    ]
    .into_iter()
    .map(|(pattern, replacement)| (Regex::new(pattern).expect("a valid pattern"), replacement))
    .collect()
});

/// `text` with secrets, tokens, emails, URLs, IP addresses, internal hostnames, long
/// opaque blobs and @mentions replaced by placeholders. Runs on this Mac; nothing is
/// sent anywhere to do it.
pub fn redact(text: &str) -> String {
    PATTERNS
        .iter()
        .fold(text.to_string(), |text, (pattern, replacement)| {
            pattern.replace_all(&text, *replacement).into_owned()
        })
}

fn redact_lines(lines: &[String]) -> Vec<String> {
    lines.iter().map(|line| redact(line)).collect()
}

/// A path reduced to its extension, so the provider can still tell code from docs.
fn file_kind(path: &str) -> String {
    match path.rsplit_once('.') {
        Some((_, extension)) if !extension.contains('/') => format!("file.{extension}"),
        _ => "file".into(),
    }
}

/// Wraps a triage provider such as TypeSafe's Jev so what it sees is prepared first:
/// always redacted on this Mac, and with `describe`, rewritten by ChatGPT into a short
/// neutral description so the provider sees no code, names or paths.
pub struct JevPrep {
    inner: Arc<dyn TriageProvider>,
    describe: Option<Assistant>,
    model_key: String,
}

impl JevPrep {
    /// Prepares what `inner` sees; `describe` also has ChatGPT describe the change.
    pub fn new(inner: Arc<dyn TriageProvider>, describe: Option<Assistant>) -> Self {
        let model_key = format!(
            "{}+{}",
            inner.model(),
            if describe.is_some() {
                "described"
            } else {
                "redacted"
            }
        );
        Self {
            inner,
            describe,
            model_key,
        }
    }

    fn describe(
        &self,
        assistant: &Assistant,
        what: &str,
        input: serde_json::Value,
    ) -> Result<String, TriageError> {
        let instructions = format!(
            "Rewrite this {what} as a short neutral description, at most 80 words, that another classifier can rate without seeing it. Keep what kind of change or problem it is, how serious it sounds, and what was agreed. Leave out code, identifiers, names, paths, URLs, people and companies. Shape: {{\"description\": \"…\"}}"
        );
        let answer = assistant
            .ask_json(Priority::Background, &instructions, &input)
            .map_err(|error| TriageError(error.to_string()))?;
        text(&answer["description"])
            .map(|description| redact(&description))
            .ok_or_else(|| TriageError("ChatGPT gave no description.".into()))
    }
}

impl TriageProvider for JevPrep {
    fn id(&self) -> &str {
        self.inner.id()
    }

    fn model(&self) -> &str {
        &self.model_key
    }

    fn triage_finding(&self, finding: &FindingInput) -> Result<FindingTriage, TriageError> {
        let prepared = match &self.describe {
            Some(assistant) => FindingInput::new(
                file_kind(&finding.file),
                0,
                self.describe(
                    assistant,
                    "code review finding and the code it points at",
                    json!(finding),
                )?,
                Vec::new(),
            ),
            None => FindingInput::new(
                redact(&finding.file),
                finding.line,
                redact(&finding.finding),
                redact_lines(&finding.code),
            ),
        };
        self.inner.triage_finding(&prepared)
    }

    fn label_thread(&self, thread: &ThreadInput) -> Result<ThreadLabel, TriageError> {
        let prepared = match &self.describe {
            Some(assistant) => ThreadInput::new(
                file_kind(&thread.file),
                0,
                vec![Comment::new(
                    "summary",
                    self.describe(assistant, "code review conversation", json!(thread))?,
                )],
                Vec::new(),
            ),
            None => {
                let mut people: HashMap<String, String> = HashMap::new();
                let comments = thread
                    .comments
                    .iter()
                    .map(|comment| {
                        let next = format!("person-{}", people.len() + 1);
                        let alias = people.entry(comment.author.clone()).or_insert(next).clone();
                        Comment::new(alias, redact(&comment.text))
                    })
                    .collect();
                ThreadInput::new(
                    redact(&thread.file),
                    thread.line,
                    comments,
                    redact_lines(&thread.code),
                )
            }
        };
        self.inner.label_thread(&prepared)
    }

    fn rate_pull_request(
        &self,
        pull_request: &PullRequestInput,
    ) -> Result<PullRequestRisk, TriageError> {
        let mut prepared = pull_request.clone();
        prepared.title = redact(&pull_request.title);
        prepared.head_branch = redact(&pull_request.head_branch);
        prepared.labels = pull_request
            .labels
            .iter()
            .map(|label| redact(label))
            .collect();
        match &self.describe {
            Some(assistant) => {
                prepared.description =
                    self.describe(assistant, "pull request", json!(pull_request))?;
                prepared.title = "Pull request".into();
                prepared.head_branch = "change".into();
                prepared.paths = pull_request
                    .paths
                    .iter()
                    .map(|path| file_kind(path))
                    .collect();
            }
            None => {
                prepared.description = redact(&pull_request.description);
                prepared.paths = pull_request.paths.iter().map(|path| redact(path)).collect();
            }
        }
        self.inner.rate_pull_request(&prepared)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::testing::assistant;

    #[test]
    fn secrets_people_and_places_are_replaced() {
        let text = "token=ghp_abcdefghijklmnopqrstuvwxyz0123 mail ops@acme.io see https://acme.io/x and db.prod.internal 10.0.0.12, ping @tanya-o; api_key: \"s3cr3t-value\" AKIAABCDEFGHIJKLMNOP";
        let redacted = redact(text);
        for gone in [
            "ghp_",
            "ops@acme.io",
            "https://acme.io",
            "db.prod.internal",
            "10.0.0.12",
            "@tanya-o",
            "s3cr3t-value",
            "AKIA",
        ] {
            assert!(!redacted.contains(gone), "{gone} left in: {redacted}");
        }
        assert!(redacted.contains("@someone"));
        assert_eq!(
            redact("fn apply_push(&mut self) -> bool"),
            "fn apply_push(&mut self) -> bool",
            "code stays"
        );
    }

    /// Records what the wrapped provider was shown.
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
            Ok(FindingTriage::new(triage::Severity::Minor, 0.9, 0.5, None))
        }
        fn label_thread(&self, thread: &ThreadInput) -> Result<ThreadLabel, TriageError> {
            self.0
                .lock()
                .unwrap()
                .push(serde_json::to_string(thread).unwrap());
            Ok(ThreadLabel::new(triage::ThreadKind::Nit, 0.9, 0.1))
        }
        fn rate_pull_request(&self, pr: &PullRequestInput) -> Result<PullRequestRisk, TriageError> {
            self.0
                .lock()
                .unwrap()
                .push(serde_json::to_string(pr).unwrap());
            Ok(PullRequestRisk::new(
                triage::ChangeKind::Fix,
                0.9,
                triage::Risk::Low,
                0.9,
            ))
        }
    }

    #[test]
    fn jev_sees_redacted_text_or_only_a_description() {
        let finding = FindingInput::new(
            "crates/billing/src/charge.rs",
            31,
            "Logs the card token for jane@acme.io",
            vec!["+ log::info!(\"{}\", card.token);".into()],
        );
        let seen = Arc::new(Seen(Mutex::new(Vec::new())));
        let redacting = JevPrep::new(seen.clone(), None);
        assert_eq!(
            redacting.model(),
            "jev-latest+redacted",
            "prepared answers are cached apart"
        );
        redacting.triage_finding(&finding).unwrap();
        assert!(!seen.0.lock().unwrap()[0].contains("jane@acme.io"));

        let (assistant, account) = assistant(|_| {
            r#"{"description": "A payment secret is written to logs. Serious."}"#.into()
        });
        let describing = JevPrep::new(seen.clone(), Some(assistant));
        assert_eq!(describing.model(), "jev-latest+described");
        describing.triage_finding(&finding).unwrap();
        let shown = seen.0.lock().unwrap()[1].clone();
        assert!(
            !shown.contains("card.token")
                && !shown.contains("billing")
                && !shown.contains("charge"),
            "no code or path: {shown}"
        );
        assert!(shown.contains("file.rs") && shown.contains("payment secret"));
        assert!(
            account.asked()[0].input.contains("card.token"),
            "ChatGPT saw the code to describe it"
        );

        let thread = ThreadInput::new(
            "a.rs",
            3,
            vec![
                Comment::new("tanya", "Fix this @mark"),
                Comment::new("mark", "Done"),
            ],
            Vec::new(),
        );
        redacting.label_thread(&thread).unwrap();
        let shown = seen.0.lock().unwrap()[2].clone();
        assert!(
            shown.contains("person-1") && shown.contains("person-2") && !shown.contains("tanya"),
            "{shown}"
        );
    }
}
