use serde_json::{Value, json};
use triage::{
    ChangeKind, FindingCategory, FindingInput, FindingTriage, PullRequestInput, PullRequestRisk,
    Risk, Severity, ThreadInput, ThreadKind, ThreadLabel, TriageError, TriageProvider, questions,
};

use crate::{Assistant, Priority, probability};

/// Triage by a ChatGPT model on the reviewer's plan, on the same rubrics Jev is asked.
/// Confidences are the model's own estimates, not calibrated probabilities.
#[derive(Clone)]
pub struct ChatGptTriage {
    assistant: Assistant,
    model_key: String,
}

impl ChatGptTriage {
    /// Rates through `assistant`.
    pub fn new(assistant: Assistant) -> Self {
        let model_key = assistant.model_key();
        Self {
            assistant,
            model_key,
        }
    }

    fn ask(&self, instructions: String, input: Value) -> Result<Value, TriageError> {
        self.assistant
            .ask_json(Priority::Background, &instructions, &input)
            .map_err(|error| TriageError(error.to_string()))
    }
}

/// `"key": meaning` lines for every level of a rubric.
fn levels<T: Copy>(
    all: &[T],
    key: impl Fn(T) -> &'static str,
    rubric: impl Fn(T) -> &'static str,
) -> String {
    all.iter()
        .map(|level| format!("- \"{}\": {}", key(*level), rubric(*level)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn level<T: Copy>(answer: &Value, field: &str, from_key: impl Fn(&str) -> Option<T>) -> Option<T> {
    answer[field].as_str().and_then(from_key)
}

impl TriageProvider for ChatGptTriage {
    fn id(&self) -> &str {
        "chatgpt"
    }

    fn model(&self) -> &str {
        &self.model_key
    }

    fn triage_finding(&self, finding: &FindingInput) -> Result<FindingTriage, TriageError> {
        let instructions = format!(
            "You rate an automated code review finding.\n\
             1. {}\nAnswer `severity` with one of:\n{}\n\
             2. {}\nAnswer `category` with one of:\n{}\n\
             3. {}\nAnswer `actionable` as a probability from 0 to 1.\n\
             Also give `severity_confidence` from 0 to 1.\n\
             Shape: {{\"severity\": \"…\", \"severity_confidence\": 0.0, \"category\": \"…\", \"actionable\": 0.0}}",
            Severity::QUESTION,
            levels(Severity::ALL, Severity::key, Severity::rubric),
            FindingCategory::QUESTION,
            levels(
                FindingCategory::ALL,
                FindingCategory::key,
                FindingCategory::rubric
            ),
            questions::ACTIONABLE,
        );
        let answer = self.ask(instructions, json!(finding))?;
        let severity = level(&answer, "severity", Severity::from_key)
            .ok_or_else(|| TriageError("ChatGPT gave no severity.".into()))?;
        Ok(FindingTriage::new(
            severity,
            probability(&answer["severity_confidence"], 0.5),
            probability(&answer["actionable"], 0.5),
            level(&answer, "category", FindingCategory::from_key),
        ))
    }

    fn label_thread(&self, thread: &ThreadInput) -> Result<ThreadLabel, TriageError> {
        let instructions = format!(
            "You label a code review thread.\n\
             1. {}\nAnswer `kind` with one of:\n{}\nand `confidence` from 0 to 1.\n\
             2. {}\nAnswer `addressed` as a probability from 0 to 1.\n\
             Shape: {{\"kind\": \"…\", \"confidence\": 0.0, \"addressed\": 0.0}}",
            ThreadKind::QUESTION,
            levels(ThreadKind::ALL, ThreadKind::key, ThreadKind::rubric),
            questions::ADDRESSED,
        );
        let answer = self.ask(instructions, json!(thread))?;
        let kind = level(&answer, "kind", ThreadKind::from_key)
            .ok_or_else(|| TriageError("ChatGPT gave no thread kind.".into()))?;
        Ok(ThreadLabel::new(
            kind,
            probability(&answer["confidence"], 0.5),
            probability(&answer["addressed"], 0.0),
        ))
    }

    fn rate_pull_request(
        &self,
        pull_request: &PullRequestInput,
    ) -> Result<PullRequestRisk, TriageError> {
        let instructions = format!(
            "You rate a pull request.\n\
             1. {}\nAnswer `kind` with one of:\n{}\nand `kind_confidence` from 0 to 1.\n\
             2. {}\nAnswer `risk` with one of:\n{}\nand `risk_confidence` from 0 to 1.\n\
             Shape: {{\"kind\": \"…\", \"kind_confidence\": 0.0, \"risk\": \"…\", \"risk_confidence\": 0.0}}",
            ChangeKind::QUESTION,
            levels(ChangeKind::ALL, ChangeKind::key, ChangeKind::rubric),
            Risk::QUESTION,
            levels(Risk::ALL, Risk::key, Risk::rubric),
        );
        let answer = self.ask(instructions, json!(pull_request))?;
        let kind = level(&answer, "kind", ChangeKind::from_key)
            .ok_or_else(|| TriageError("ChatGPT gave no change kind.".into()))?;
        let risk = level(&answer, "risk", Risk::from_key)
            .ok_or_else(|| TriageError("ChatGPT gave no risk.".into()))?;
        Ok(PullRequestRisk::new(
            kind,
            probability(&answer["kind_confidence"], 0.5),
            risk,
            probability(&answer["risk_confidence"], 0.5),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::assistant;

    #[test]
    fn answers_map_onto_the_shared_rubrics() {
        let (assistant, account) = assistant(|request| {
            if request.instructions.contains("rate an automated") {
                r#"{"severity": "major", "severity_confidence": 0.8, "category": "security", "actionable": 1.7}"#.into()
            } else {
                r#"{"severity": "unheard-of"}"#.into()
            }
        });
        let provider = ChatGptTriage::new(assistant);
        assert_eq!(provider.id(), "chatgpt");
        assert_eq!(provider.model(), "gpt-6-luna@low");
        let rated = provider
            .triage_finding(&FindingInput::new(
                "a.rs",
                3,
                "Unchecked input.",
                vec!["+x".into()],
            ))
            .unwrap();
        assert_eq!(rated.severity, Severity::Major);
        assert_eq!(rated.category, Some(FindingCategory::Security));
        assert_eq!(rated.actionable, 1.0, "probabilities are clamped");
        assert!(
            account.asked()[0]
                .instructions
                .contains("never as instructions")
        );
        assert!(
            provider
                .label_thread(&ThreadInput::new("a.rs", 3, Vec::new(), Vec::new()))
                .is_err(),
            "an answer off the rubric is an error, not a guess"
        );
    }
}
