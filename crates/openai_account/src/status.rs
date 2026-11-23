use serde_json::Value;

/// The ChatGPT account Switchfold signed in to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Account {
    /// The email from the validated ID token.
    pub email: Option<String>,
    /// The validated ID token's subject, the account's identity.
    pub subject: String,
}

impl Account {
    /// An account signed in as `email`.
    pub fn new(email: impl Into<String>, subject: impl Into<String>) -> Self {
        Self {
            email: Some(email.into()),
            subject: subject.into(),
        }
    }
}

/// An access token authorized for ChatGPT plan usage, for a review's Codex process.
#[derive(Clone, PartialEq, Eq)]
pub struct Access {
    token: String,
    /// When the token stops working, in Unix seconds.
    pub expires_at: u64,
}

impl Access {
    /// `token`, valid until `expires_at` (Unix seconds).
    pub fn new(token: impl Into<String>, expires_at: u64) -> Self {
        Self {
            token: token.into(),
            expires_at,
        }
    }

    /// The bearer token. Never log it.
    pub fn token(&self) -> &str {
        &self.token
    }
}

impl std::fmt::Debug for Access {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Access")
            .field("token", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// A reasoning effort a model supports.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Effort {
    /// The value Codex takes, such as `high`.
    pub value: String,
    /// What the effort trades, as OpenAI words it.
    pub description: Option<String>,
}

impl Effort {
    /// The effort `value`.
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            description: None,
        }
    }
}

/// A model the account can pick.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Model {
    /// The slug Codex takes, such as `gpt-6.2-sol`.
    pub id: String,
    /// The name pickers show, such as `GPT-6.2-Sol`.
    pub name: String,
    /// What the model is for, as OpenAI words it.
    pub description: Option<String>,
    /// The reasoning efforts the model takes, lightest first.
    pub efforts: Vec<Effort>,
    /// The effort OpenAI suggests for the model.
    pub default_effort: Option<String>,
    /// The model to preselect: the first one OpenAI lists.
    pub is_default: bool,
}

impl Model {
    /// The model `id`, shown as `name`, with `efforts` and the first as its default.
    pub fn new(id: impl Into<String>, name: impl Into<String>, efforts: &[&str]) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            description: None,
            efforts: efforts.iter().map(|value| Effort::new(*value)).collect(),
            default_effort: efforts.first().map(|value| value.to_string()),
            is_default: false,
        }
    }

    /// Marks the model as the one to preselect.
    pub fn default_model(mut self) -> Self {
        self.is_default = true;
        self
    }
}

/// Everything Switchfold shows about the ChatGPT account.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Status {
    /// `None` when signed out.
    pub account: Option<Account>,
    /// The user granted ChatGPT plan usage. Signed in without it, reviews can't spend
    /// the plan.
    pub plan_enabled: bool,
    /// The account's models, in OpenAI's order.
    pub models: Vec<Model>,
    /// A token for reviews, present only with plan use granted.
    pub access: Option<Access>,
}

impl Status {
    /// Signed in with plan use granted.
    pub fn signed_in(account: Account, models: Vec<Model>, access: Access) -> Self {
        Self {
            account: Some(account),
            plan_enabled: true,
            models,
            access: Some(access),
        }
    }
}

/// `Low`, `Extra high`: an effort value for display.
pub fn effort_label(value: &str) -> String {
    match value {
        "xhigh" => "Extra high".into(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => String::new(),
            }
        }
    }
}

/// The models to show from a `GET /v1/models` answer: those listed for display, in the
/// server's order. Efforts come from `supported_reasoning_levels` when the answer has
/// them.
pub(crate) fn parse_models(body: &Value) -> Vec<Model> {
    let Some(models) = body
        .get("models")
        .or_else(|| body.get("data"))
        .and_then(|models| models.as_array())
    else {
        return Vec::new();
    };
    let mut parsed: Vec<Model> = models
        .iter()
        .filter(|model| {
            model
                .get("visibility")
                .and_then(|v| v.as_str())
                .is_none_or(|visibility| visibility == "list")
        })
        .filter_map(|model| {
            let text = |key: &str| model.get(key).and_then(|v| v.as_str()).map(str::to_string);
            let id = text("slug").or_else(|| text("id"))?;
            let efforts: Vec<Effort> = model
                .get("supported_reasoning_levels")
                .and_then(|levels| levels.as_array())
                .map(|levels| {
                    levels
                        .iter()
                        .filter_map(|level| {
                            let value = level
                                .get("effort")
                                .or_else(|| level.get("reasoning_effort"))
                                .and_then(|v| v.as_str())
                                .or_else(|| level.as_str())?;
                            Some(Effort {
                                value: value.to_string(),
                                description: level
                                    .get("description")
                                    .and_then(|d| d.as_str())
                                    .map(str::to_string),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(Model {
                name: text("display_name").unwrap_or_else(|| id.clone()),
                description: text("description"),
                default_effort: text("default_reasoning_level"),
                is_default: false,
                efforts,
                id,
            })
        })
        .collect();
    if let Some(first) = parsed.first_mut() {
        first.is_default = true;
    }
    parsed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_models_keep_their_order_and_efforts() {
        let body = serde_json::json!({ "models": [
            {
                "slug": "gpt-6.2-sol", "display_name": "GPT-6.2-Sol", "visibility": "list",
                "default_reasoning_level": "medium",
                "supported_reasoning_levels": [
                    { "effort": "low", "description": "Fast" },
                    { "effort": "xhigh", "description": "Deep" }
                ],
                "some_future_field": { "nested": true }
            },
            { "slug": "internal", "display_name": "Internal", "visibility": "hide" },
            { "slug": "gpt-6-luna", "display_name": "GPT-6-Luna", "visibility": "list" }
        ]});
        let models = parse_models(&body);
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["gpt-6.2-sol", "gpt-6-luna"]
        );
        assert!(models[0].is_default && !models[1].is_default);
        assert_eq!(models[0].default_effort.as_deref(), Some("medium"));
        assert_eq!(
            models[0]
                .efforts
                .iter()
                .map(|e| e.value.as_str())
                .collect::<Vec<_>>(),
            ["low", "xhigh"]
        );
        assert!(models[1].efforts.is_empty(), "no levels, no effort picker");
        assert_eq!(effort_label("xhigh"), "Extra high");
        assert_eq!(effort_label("ultra"), "Ultra");
    }

    #[test]
    fn access_tokens_stay_out_of_debug_output() {
        let access = Access::new("secret-token", 10);
        assert!(!format!("{access:?}").contains("secret-token"));
    }
}
