//! Persisted deployment-wide admission for automatic title calls and backfill.
use std::future::Future;

use layer2_core::sandbox::AgentTitleServiceError;

const TITLE_BUCKET: &str = "background:agent-titles";
const TITLES_PER_MINUTE: u32 = 6;

#[async_trait::async_trait]
pub trait TitleBudget: Send + Sync {
    async fn admit_title(&self) -> Result<bool, AgentTitleServiceError>;
}

// formal: core — Await the deployment limit once and pass the original reply and unavailable variant | title_budget::reply::title_budget_reply
pub async fn admit_title<Check, Reply, Error>(check: Check) -> Result<bool, AgentTitleServiceError>
where
    Check: FnOnce(&'static str, u32) -> Reply,
    Reply: Future<Output = Result<Option<u64>, Error>>,
{
    let observed = check(TITLE_BUCKET, TITLES_PER_MINUTE).await;
    reply::title_budget_reply(&observed, AgentTitleServiceError::GenerationUnavailable)
}

pub mod reply;
