use std::io::{BufRead as _, BufReader};
use std::time::Duration;

use serde_json::Value;

/// A request for one answer from a ChatGPT model on the reviewer's plan.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResponseRequest {
    /// The model slug, such as `gpt-6.2-sol`.
    pub model: String,
    /// The reasoning effort, when the model takes one.
    pub effort: Option<String>,
    /// What the model is told to do; sent as the Responses API's `instructions`.
    pub instructions: String,
    /// The text to work on, sent as the one user message.
    pub input: String,
}

impl ResponseRequest {
    /// Asks `model` to follow `instructions` on `input`.
    pub fn new(
        model: impl Into<String>,
        instructions: impl Into<String>,
        input: impl Into<String>,
    ) -> Self {
        Self {
            model: model.into(),
            effort: None,
            instructions: instructions.into(),
            input: input.into(),
        }
    }

    /// Sets the reasoning effort.
    pub fn with_effort(mut self, effort: Option<String>) -> Self {
        self.effort = effort;
        self
    }

    pub(crate) fn body(&self) -> Value {
        let mut body = serde_json::json!({
            "model": self.model,
            "instructions": self.instructions,
            "input": [{ "role": "user", "content": self.input }],
            "store": false,
            "stream": true,
        });
        if let Some(effort) = &self.effort {
            body["reasoning"] = serde_json::json!({ "effort": effort });
        }
        body
    }
}

/// Why a ChatGPT request gave no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RespondError {
    /// The plan's or this app's usage limit is reached. OpenAI gives no reset time, so
    /// callers pause until the reviewer resumes.
    UsageLimit(String),
    /// No ChatGPT account is signed in with plan use.
    SignedOut,
    /// Anything else, in words for the interface.
    Other(String),
}

impl std::fmt::Display for RespondError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UsageLimit(message) => write!(f, "ChatGPT usage limit reached: {message}"),
            Self::SignedOut => f.write_str("Continue with ChatGPT in Settings › Accounts first."),
            Self::Other(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for RespondError {}

/// An HTTP agent for streamed answers: no overall deadline, which would cut a long
/// stream, but a read timeout that catches a stalled one.
pub(crate) fn streaming_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_body(Some(Duration::from_secs(120)))
        .build()
        .into()
}

/// Sends `request` to `{api_base}/responses` with `token` and reads the event stream
/// through `response.completed`. Only that event counts as success.
pub(crate) fn respond(
    agent: &ureq::Agent,
    api_base: &str,
    token: &str,
    request: &ResponseRequest,
) -> Result<String, RespondError> {
    let mut response = agent
        .post(format!("{}/responses", api_base.trim_end_matches('/')))
        .header("Authorization", &format!("Bearer {token}"))
        .header("Accept", "text/event-stream")
        .header("Content-Type", "application/json")
        .send(request.body().to_string())
        .map_err(|error| RespondError::Other(format!("Couldn’t reach ChatGPT: {error}")))?;
    let status = response.status().as_u16();
    if status != 200 {
        let body = response.body_mut().read_to_string().unwrap_or_default();
        return Err(http_error(status, &body));
    }
    let reader = BufReader::new(response.body_mut().as_reader());
    let mut text = String::new();
    for line in reader.lines() {
        let line = line
            .map_err(|error| RespondError::Other(format!("ChatGPT’s answer stopped: {error}")))?;
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        let Ok(event) = serde_json::from_str::<Value>(data.trim()) else {
            continue;
        };
        match event["type"].as_str().unwrap_or_default() {
            "response.output_text.delta" => {
                text.push_str(event["delta"].as_str().unwrap_or_default())
            }
            "response.completed" => return Ok(text),
            "response.failed" | "error" => {
                let error = if event["response"]["error"].is_object() {
                    &event["response"]["error"]
                } else if event["error"].is_object() {
                    &event["error"]
                } else {
                    &event
                };
                return Err(coded_error(
                    error["code"].as_str().unwrap_or_default(),
                    error["message"]
                        .as_str()
                        .unwrap_or("ChatGPT couldn’t answer."),
                ));
            }
            "response.incomplete" => {
                return Err(RespondError::Other(
                    "ChatGPT stopped before finishing its answer.".into(),
                ));
            }
            _ => {}
        }
    }
    Err(RespondError::Other(
        "ChatGPT’s answer ended before it completed.".into(),
    ))
}

fn coded_error(code: &str, message: &str) -> RespondError {
    if code == "subscription_sharing_usage_limit_exceeded" {
        RespondError::UsageLimit(message.to_string())
    } else if code.is_empty() {
        RespondError::Other(message.to_string())
    } else {
        RespondError::Other(format!("{message} ({code})"))
    }
}

/// An error before the stream opened. Admission errors can be `{"detail": …}` rather
/// than the API's error object.
fn http_error(status: u16, body: &str) -> RespondError {
    let value: Value = serde_json::from_str(body).unwrap_or_default();
    let code = value["error"]["code"].as_str().unwrap_or_default();
    let message = value["error"]["message"]
        .as_str()
        .or_else(|| value["detail"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| body.chars().take(200).collect());
    if code.is_empty() {
        RespondError::Other(format!(
            "ChatGPT refused the request (HTTP {status}): {message}"
        ))
    } else {
        coded_error(code, &message)
    }
}

/// The JSON object in a model's answer: the whole text, or the first `{…}` in it when
/// the model wrapped it in prose or a code fence.
pub fn json_object(text: &str) -> Option<Value> {
    if let Ok(value @ Value::Object(_)) = serde_json::from_str::<Value>(text.trim()) {
        return Some(value);
    }
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    serde_json::from_str::<Value>(&text[start..=end])
        .ok()
        .filter(Value::is_object)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_never_store_and_always_stream() {
        let body = ResponseRequest::new("gpt-6-luna", "Rate it.", "text")
            .with_effort(Some("low".into()))
            .body();
        assert_eq!(body["store"], false);
        assert_eq!(body["stream"], true);
        assert_eq!(body["reasoning"]["effort"], "low");
        assert_eq!(body["input"][0]["role"], "user");
        for unsupported in ["temperature", "max_output_tokens", "metadata", "user"] {
            assert!(
                body.get(unsupported).is_none(),
                "{unsupported} is rejected on this route"
            );
        }
    }

    #[test]
    fn answers_are_read_as_json_even_inside_a_fence() {
        assert_eq!(json_object(r#"{"a":1}"#).unwrap()["a"], 1);
        assert_eq!(
            json_object("Here:\n```json\n{\"a\": 2}\n```").unwrap()["a"],
            2
        );
        assert!(json_object("no json").is_none());
    }

    #[test]
    fn error_bodies_become_usage_limits_or_messages() {
        assert!(matches!(
            http_error(
                429,
                r#"{"error":{"code":"subscription_sharing_usage_limit_exceeded","message":"Limit"}}"#
            ),
            RespondError::UsageLimit(_)
        ));
        assert_eq!(
            http_error(503, r#"{"detail":"not enabled"}"#).to_string(),
            "ChatGPT refused the request (HTTP 503): not enabled"
        );
    }
}
