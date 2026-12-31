//! Shared SDK fixtures replayed against real in-memory REST composition.

use std::collections::BTreeMap;
use std::path::PathBuf;

use axum::Router;
use layer2_core::Authorization;
use serde::{Deserialize, Serialize};
use serde_json::Value;

mod account_deletion_cases;
mod account_quota_cases;
mod admission_control_cases;
mod agent_access_cases;
mod agent_cases;
mod agent_customization_cases;
mod agent_event_cases;
mod agent_restart_cases;
mod agent_worktree_recovery_cases;
mod artifact_cases;
mod attachment_cases;
mod authoring_cases;
mod binding_cases;
mod binding_media_cases;
mod bot_cases;
mod bot_setup_cases;
mod capacity_recovery_cases;
mod channel_usage_cases;
mod corpus;
mod creation_inventory_cases;
mod creation_outcome_cases;
mod credential_cases;
mod deliverable_cases;
mod desktop_cases;
mod document_cases;
mod domains;
mod event_worker_cases;
mod experience_cases;
mod fault_cases;
pub(crate) mod filesystem_cases;
pub(crate) mod filesystem_runtime;
mod gateway_cases;
mod gateway_interaction_cases;
mod inventory;
mod inventory_cases;
mod legal_consent_cases;
mod lifecycle_cases;
mod lifecycle_result_contract;
mod message_feedback_cases;
mod metrics_cases;
mod platform_spend_cases;
mod provenance_cases;
mod provider_association_cases;
mod queued_cancellation_cases;
mod queued_input_cases;
mod replay;
mod resource_revocation_cases;
mod response_control_cases;
mod response_headers;
mod responses_v2_cases;
mod retained_clients;
mod retained_output_cases;
mod retained_recovery_cases;
mod runtime_canary_cases;
mod runtime_capacity_cases;
mod runtime_migration_cases;
mod runtime_update_cases;
mod sandbox_command_cases;
mod sandbox_inventory_cases;
mod share_cases;
mod share_link_cases;
mod shared_agent_cases;
mod shared_hierarchy_cases;
mod shared_source_cases;
mod shared_stream_cases;
mod source_cases;
mod state_cases;
mod suggestion_cases;
mod symbols;
mod task_experience_cases;
mod tenant_isolation;
mod trigger_cases;
mod usage_cases;
mod warm_pool_cases;
mod workspace_prepare_recovery_cases;

use symbols::Symbols;

pub(crate) struct Scenario {
    pub router: Router,
    pub subject: Option<&'static str>,
    pub authorization: Authorization,
    pub symbols: BTreeMap<String, Value>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Corpus {
    version: u32,
    cases: Vec<Case>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Case {
    pub id: String,
    pub operation: String,
    pub scenario: String,
    pub request: RequestFixture,
    pub response: ResponseFixture,
    #[serde(default)]
    pub captures: BTreeMap<String, String>,
    #[serde(
        default,
        rename = "headerCaptures",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub header_captures: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RequestFixture {
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
    #[serde(default, rename = "rawBody", skip_serializing_if = "Option::is_none")]
    pub raw_body: Option<String>,
    #[serde(
        default,
        rename = "rawBodyRepeat",
        skip_serializing_if = "Option::is_none"
    )]
    pub raw_body_repeat: Option<usize>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ResponseFixture {
    pub status: u16,
    #[serde(default, rename = "setCookies", skip_serializing_if = "Vec::is_empty")]
    pub set_cookies: Vec<String>,
    pub headers: BTreeMap<String, String>,
    pub body: Value,
    #[serde(rename = "bodyKind")]
    pub body_kind: BodyKind,
    #[serde(default, rename = "streamPrefix", skip_serializing_if = "is_false")]
    pub stream_prefix: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum BodyKind {
    Json,
    Sse,
    Empty,
    Text,
}

fn directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/public-contract")
}

fn paths() -> Vec<PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(directory())
        .expect("public contract fixtures exist")
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|value| value == "json"))
        .collect();
    paths.sort();
    assert!(
        !paths.is_empty(),
        "public contract corpus must not be empty"
    );
    paths
}

async fn scenario(name: &str) -> Scenario {
    if let Some(scenario) = agent_restart_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = creation_outcome_cases::scenario(name) {
        return scenario;
    }
    if let Some(scenario) = super::admin::tests::binding_holds_tests::contract_scenario(name) {
        return scenario;
    }
    if let Some(scenario) = super::agent_original_request::tests::contract_scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = runtime_canary_cases::scenario(name) {
        return scenario;
    }
    if let Some(scenario) = Box::pin(runtime_migration_cases::scenario(name)).await {
        return scenario;
    }
    if let Some(scenario) = super::privacy_export::tests::contract_scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = super::guild_shares::tests::contract_scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = resource_revocation_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = super::admin::runtime_switches::tests::scenario(name) {
        return scenario;
    }
    if let Some(scenario) = platform_spend_cases::scenario(name) {
        return scenario;
    }
    if let Some(scenario) = admission_control_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = account_deletion_cases::scenario(name) {
        return scenario;
    }
    if let Some(scenario) = account_quota_cases::scenario(name) {
        return scenario;
    }
    if let Some(scenario) = legal_consent_cases::scenario(name) {
        return scenario;
    }
    if let Some(scenario) = capacity_recovery_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = task_experience_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = Box::pin(deliverable_cases::scenario(name)).await {
        return scenario;
    }
    if let Some(scenario) = metrics_cases::scenario(name) {
        return scenario;
    }
    if let Some(scenario) = usage_cases::scenario(name) {
        return scenario;
    }
    if let Some(scenario) = binding_media_cases::scenario(name) {
        return scenario;
    }
    if let Some(scenario) = agent_worktree_recovery_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = Box::pin(desktop_cases::scenario(name)).await {
        return scenario;
    }
    if let Some(scenario) = workspace_prepare_recovery_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = document_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = Box::pin(filesystem_cases::scenario(name)).await {
        return scenario;
    }
    if let Some(scenario) = Box::pin(share_link_cases::scenario(name)).await {
        return scenario;
    }
    if let Some(scenario) = message_feedback_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = suggestion_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = retained_recovery_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = runtime_update_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = attachment_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = agent_customization_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = agent_access_cases::scenario(name) {
        return scenario;
    }
    if let Some(scenario) = warm_pool_cases::scenario(name) {
        return scenario;
    }
    if let Some(scenario) = lifecycle_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = bot_setup_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = gateway_interaction_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = event_worker_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = bot_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = binding_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = queued_input_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = queued_cancellation_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = agent_event_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = response_control_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = provider_association_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = channel_usage_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = artifact_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = sandbox_command_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = creation_inventory_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = provenance_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = responses_v2_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = shared_stream_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = sandbox_inventory_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = shared_hierarchy_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = shared_source_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = inventory_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = shared_agent_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = share_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = source_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = credential_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = authoring_cases::scenario(name) {
        return scenario;
    }
    if let Some(scenario) = state_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = fault_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = gateway_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = agent_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = domains::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = experience_cases::scenario(name).await {
        return scenario;
    }
    if let Some(scenario) = retained_output_cases::scenario(name).await {
        return scenario;
    }
    trigger_cases::scenario(name)
        .await
        .unwrap_or_else(|| panic!("unknown contract scenario {name}"))
}

#[tokio::test]
async fn shared_public_contract_matches_real_backend() {
    corpus::run_contracts(false).await;
}
