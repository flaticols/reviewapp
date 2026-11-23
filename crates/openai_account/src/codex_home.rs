use std::path::Path;

/// The variable Codex reads the access token from, as the provider below names it.
pub const ACCESS_TOKEN_ENV: &str = "ACCESS_TOKEN";

/// The variable that points Codex at its configuration folder.
pub const CODEX_HOME_ENV: &str = "CODEX_HOME";

/// Writes the Codex configuration that sends inference to the Responses API at
/// `api_base` with the token in [`ACCESS_TOKEN_ENV`], as OpenAI's Codex app-server
/// guide for ChatGPT plan usage sets it up. Run Codex with [`CODEX_HOME_ENV`] set to
/// `dir`.
pub fn write_codex_home(dir: &Path, api_base: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let config = format!(
        r#"# Written by Switchfold for reviews on the ChatGPT plan. Rewritten on every review.
model_provider = "openai_chatgpt_plan"

[model_providers.openai_chatgpt_plan]
name = "ChatGPT plan"
base_url = {base_url}
env_key = "{ACCESS_TOKEN_ENV}"
wire_api = "responses"
requires_openai_auth = false
supports_websockets = false
"#,
        base_url = serde_json::Value::String(api_base.to_string()),
    );
    let partial = dir.join("config.toml.partial");
    std::fs::write(&partial, config)?;
    std::fs::rename(partial, dir.join("config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_config_names_the_plan_provider() {
        let dir = std::env::temp_dir().join(format!("codex-home-{}", std::process::id()));
        write_codex_home(&dir, "https://api.openai.com/v1").unwrap();
        let config = std::fs::read_to_string(dir.join("config.toml")).unwrap();
        assert!(config.contains(r#"model_provider = "openai_chatgpt_plan""#));
        assert!(config.contains(r#"base_url = "https://api.openai.com/v1""#));
        assert!(config.contains(r#"env_key = "ACCESS_TOKEN""#));
        assert!(config.contains("requires_openai_auth = false"));
        std::fs::remove_dir_all(dir).ok();
    }
}
