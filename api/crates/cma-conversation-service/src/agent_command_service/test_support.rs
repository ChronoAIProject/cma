//! The command service over the shared in-memory hierarchy.

use super::*;
use layer2_core::sandbox::{
    command_test_support::{admission_fixture, Authority},
    store::InMemorySandboxStore,
    Agent,
};

pub(crate) async fn setup(
    authority: Authority,
) -> (
    Arc<InMemorySandboxStore>,
    Arc<AgentCommandService>,
    Arc<Authority>,
    Agent,
) {
    let (store, access, authority, agent) = admission_fixture(authority).await;
    let service = AgentCommandService::new(store.clone(), access, authority.clone())
        .with_task_experience(Arc::new(
            serde_json::from_value(serde_json::json!({
                "mode": "all", "accounts": [], "capabilities": ["suggested_followup_admission"]
            }))
            .unwrap(),
        ));
    (store, service, authority, agent)
}
