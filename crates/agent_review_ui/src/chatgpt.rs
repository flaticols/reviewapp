//! Running Codex on the reviewer's ChatGPT plan.

use app_state_ui::StoresExt as _;
use gpui_kit::App;
use settings_model::AgentConfig;

/// Tokens this close to expiring aren't handed to a review; the store renews them well
/// before.
const MIN_TOKEN_LIFE: u64 = 60;

/// The environment that makes `agent` spend the ChatGPT plan: `CODEX_HOME` pointing at
/// Switchfold's Codex configuration for the plan, and the access token. Empty for other
/// agents, or when no ChatGPT account is signed in, so Codex falls back to its own
/// sign-in.
pub(crate) fn env(agent: &AgentConfig, cx: &App) -> Result<Vec<(String, String)>, String> {
    let chatgpt = cx.stores().chatgpt().read(cx);
    if !agent.uses_chatgpt() || !chatgpt.is_signed_in() {
        return Ok(Vec::new());
    }
    let access = chatgpt
        .access()
        .filter(|access| access.expires_at > now() + MIN_TOKEN_LIFE)
        .ok_or("The ChatGPT sign-in is being renewed. Try again in a moment.")?;
    let api_base = chatgpt
        .api_base()
        .unwrap_or_else(|| "https://api.openai.com/v1".into());
    // The configuration holds no secret, so a temporary folder will do when the home
    // folder can't be written.
    let preferred = cx
        .stores()
        .settings()
        .read(cx)
        .home()
        .map(|home| home.join(".switchfold/codex-chatgpt"));
    let fallback = std::env::temp_dir().join("switchfold-codex-chatgpt");
    let home = preferred
        .into_iter()
        .chain([fallback])
        .find(|dir| openai_account::write_codex_home(dir, &api_base).is_ok())
        .ok_or("Couldn’t write Codex’s settings for the ChatGPT plan.")?;
    Ok(vec![
        (
            openai_account::CODEX_HOME_ENV.to_string(),
            home.display().to_string(),
        ),
        (
            openai_account::ACCESS_TOKEN_ENV.to_string(),
            access.token().to_string(),
        ),
    ])
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}
