//! Triage in the app, whichever provider answers: [`TriageStore`] watches the pull
//! request list and each loaded pull request, asks the provider about what is new or
//! changed, and keeps the answers so the list and review screens can show them.

mod inputs;
mod store;

pub use store::{Composer, TriageStore, TriageStoreExt, provider_key};

/// What a triage provider is shown of `pull_request`.
pub fn pull_request_input(pull_request: &pr_model::PullRequest) -> triage::PullRequestInput {
    inputs::pull_request(pull_request)
}
