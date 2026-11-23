use serde_json::json;

use crate::{AssistError, Assistant, Priority, text};

/// An agent the reviewer could start, with the models and efforts it offers.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct ReviewOption {
    /// The agent's id in settings.
    pub agent_id: String,
    /// The agent's name, as the reviewer knows it.
    pub agent_name: String,
    /// Model ids, each with the efforts it takes.
    pub models: Vec<(String, Vec<String>)>,
}

impl ReviewOption {
    /// Agent `agent_id` shown as `agent_name`, offering `models`.
    pub fn new(
        agent_id: impl Into<String>,
        agent_name: impl Into<String>,
        models: Vec<(String, Vec<String>)>,
    ) -> Self {
        Self {
            agent_id: agent_id.into(),
            agent_name: agent_name.into(),
            models,
        }
    }
}

/// How to review a pull request, as suggested.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReviewSuggestion {
    /// One of the offered agents.
    pub agent_id: String,
    /// One of that agent's models, when it offers any.
    pub model: Option<String>,
    /// One of that model's efforts.
    pub effort: Option<String>,
    /// Thorough rather than quick.
    pub thorough: bool,
    /// Why, in a sentence.
    pub reason: String,
}

/// Suggests an agent, model, effort and depth for a pull request, from its `facts`
/// (size, paths, kind). Only values among `options` are accepted; anything else is
/// dropped rather than trusted.
pub fn suggest_review(
    assistant: &Assistant,
    facts: &serde_json::Value,
    options: &[ReviewOption],
) -> Result<ReviewSuggestion, AssistError> {
    let answer = assistant.ask_json(
        Priority::OnDemand,
        "Pick how an AI agent should review this pull request: which agent, model and reasoning effort from the options, and whether to review thoroughly (explore callers and tests) or quickly (read the diff). Prefer lighter settings for small, low-risk changes and heavier ones for risky or large ones. Shape: {\"agent_id\": \"…\", \"model\": \"…\", \"effort\": \"…\", \"thorough\": true, \"reason\": \"…\"}",
        &json!({ "pull_request": facts, "options": options }),
    )?;
    let agent_id = answer["agent_id"].as_str().unwrap_or_default();
    let option = options
        .iter()
        .find(|option| option.agent_id == agent_id)
        .ok_or_else(|| {
            AssistError::Failed("ChatGPT suggested an agent that isn’t offered.".into())
        })?;
    let model = answer["model"]
        .as_str()
        .and_then(|model| option.models.iter().find(|(id, _)| id == model));
    let effort = model.and_then(|(_, efforts)| {
        answer["effort"]
            .as_str()
            .filter(|effort| efforts.iter().any(|offered| offered == effort))
            .map(str::to_string)
    });
    Ok(ReviewSuggestion {
        agent_id: option.agent_id.clone(),
        model: model.map(|(id, _)| id.clone()),
        effort,
        thorough: answer["thorough"].as_bool().unwrap_or(true),
        reason: text(&answer["reason"]).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::assistant;

    #[test]
    fn suggestions_keep_only_offered_values() {
        let options = [ReviewOption::new(
            "codex",
            "Codex",
            vec![("gpt-6.2-sol".into(), vec!["low".into(), "high".into()])],
        )];
        let (picks, _) = assistant(|_| {
            r#"{"agent_id": "codex", "model": "gpt-6.2-sol", "effort": "ultra", "thorough": false, "reason": "Small docs change."}"#.into()
        });
        let suggestion = suggest_review(&picks, &json!({ "files": 1 }), &options).unwrap();
        assert_eq!(suggestion.model.as_deref(), Some("gpt-6.2-sol"));
        assert_eq!(
            suggestion.effort, None,
            "an effort the model doesn't offer is dropped"
        );
        assert!(!suggestion.thorough);
        let (rogue, _) = assistant(|_| r#"{"agent_id": "rogue"}"#.into());
        assert!(suggest_review(&rogue, &json!({}), &options).is_err());
    }
}
