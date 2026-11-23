use serde_json::json;

use crate::{AssistError, Assistant, Priority, text};

/// A one-line summary of a pull request for the inbox, at most about 120 characters.
pub fn summarize_pull_request(
    assistant: &Assistant,
    title: &str,
    description: &str,
    paths: &[String],
) -> Result<String, AssistError> {
    let answer = assistant.ask_json(
        Priority::Background,
        "Summarize what this pull request changes in one plain sentence of at most 120 characters, for a reviewer scanning an inbox. Say what changes and where, not how good it is. Shape: {\"summary\": \"…\"}",
        &json!({ "title": title, "description": description, "changed_paths": paths }),
    )?;
    text(&answer["summary"]).ok_or_else(|| AssistError::Failed("ChatGPT gave no summary.".into()))
}

/// What changed since the reviewer last reviewed: a short paragraph from the new
/// commits and their diff.
pub fn digest_push(
    assistant: &Assistant,
    title: &str,
    commits: &[String],
    patch: &str,
) -> Result<String, AssistError> {
    let answer = assistant.ask_json(
        Priority::Background,
        "A reviewer already reviewed this pull request; these commits came after. In at most three short sentences, say what changed since then and anything the reviewer should look at again. Shape: {\"digest\": \"…\"}",
        &json!({ "title": title, "new_commits": commits, "diff": patch }),
    )?;
    text(&answer["digest"]).ok_or_else(|| AssistError::Failed("ChatGPT gave no digest.".into()))
}

/// Why a check failed, from the end of its log.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CheckExplanation {
    /// What failed, in a sentence.
    pub summary: String,
    /// The likely cause.
    pub cause: Option<String>,
    /// What to try next.
    pub next_step: Option<String>,
}

/// Explains a failing check from `log_tail`, the last lines of its log. Asked for by
/// the reviewer, so it may use the budget kept back from background work.
pub fn explain_check(
    assistant: &Assistant,
    check: &str,
    log_tail: &str,
) -> Result<CheckExplanation, AssistError> {
    let answer = assistant.ask_json(
        Priority::OnDemand,
        "Explain why this CI check failed, from the end of its log. Be specific: name the failing test, step or error. If the log doesn't show the cause, say so. Shape: {\"summary\": \"…\", \"cause\": \"…\", \"next_step\": \"…\"}",
        &json!({ "check": check, "log": log_tail }),
    )?;
    Ok(CheckExplanation {
        summary: text(&answer["summary"])
            .ok_or_else(|| AssistError::Failed("ChatGPT gave no explanation.".into()))?,
        cause: text(&answer["cause"]),
        next_step: text(&answer["next_step"]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::assistant;

    #[test]
    fn summaries_read_their_fields() {
        let (assistant, account) = assistant(|request| {
            if request.instructions.contains("CI check") {
                r#"{"summary": "snapshot test failed", "cause": "", "next_step": "update snapshots"}"#.into()
            } else {
                r#"{"summary": "Renders the thread as one scroll."}"#.into()
            }
        });
        assert_eq!(
            summarize_pull_request(&assistant, "t", "d", &["a.rs".into()]).unwrap(),
            "Renders the thread as one scroll."
        );
        let explained = explain_check(&assistant, "ci / snapshot", "FAILED").unwrap();
        assert_eq!(explained.cause, None, "an empty cause is no cause");
        assert_eq!(explained.next_step.as_deref(), Some("update snapshots"));
        assert_eq!(account.asked().len(), 2);
    }
}
