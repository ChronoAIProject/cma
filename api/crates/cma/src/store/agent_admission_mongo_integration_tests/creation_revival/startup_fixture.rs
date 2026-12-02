use super::*;
use layer2_core::sandbox::Agent;

async fn startup_parent(
    suffix: &str,
    native: bool,
) -> (Client, String, MongoSandboxStore, AgentAdmission) {
    let (client, database, store, sandbox, _, mut admission) = super::super::fixture(suffix).await;
    bind_startup_parent(&store, sandbox, native).await;
    admission.event_at = layer2_core::now_rfc3339();
    (client, database, store, admission)
}

async fn bind_startup_parent(store: &MongoSandboxStore, mut sandbox: Sandbox, native: bool) {
    let previous = sandbox.revision;
    sandbox.revision += 1;
    sandbox.lifecycle.runtime_generation_high_water = 1;
    if native {
        let home = native_home(&sandbox.id);
        sandbox.runtime = Some(native_binding(&home));
        sandbox.lifecycle.home = Some(Box::new(home));
    } else {
        sandbox.runtime = Some(layer2_core::sandbox::RuntimeBinding {
            boot_id: Some("a".repeat(32)),
            runtime_id: "fixture-runtime".into(),
            runtime_version: "fixture".into(),
            provision_generation: Some(1),
            bound_at: NOW.into(),
        });
        crate::store::agent_admission::commit::attach_startup_fixture_home(&mut sandbox);
    }
    store.save_sandbox(previous, sandbox).await.unwrap();
}

pub(in crate::store) async fn c3b_independent_idle_startup(
    store: &MongoSandboxStore,
    suffix: &str,
) -> Agent {
    let sandbox = super::super::sandbox(suffix);
    let workspace = super::super::workspace(&sandbox, suffix);
    store.create_sandbox(sandbox.clone()).await.unwrap();
    store.create_workspace(workspace.clone()).await.unwrap();
    bind_startup_parent(store, sandbox, true).await;
    let mut admission = super::super::admission(&workspace, suffix);
    admission.event_at = layer2_core::now_rfc3339();
    let result = store.admit_agent(admission).await.unwrap();
    assert!(matches!(result, AgentAdmissionResult::Created(_)));
    result.creation().agent.clone()
}

pub(in crate::store) async fn c3b_idle_startup_fixture(
    suffix: &str,
) -> (Client, String, MongoSandboxStore, AgentAdmission) {
    let (client, database, store, admission) = startup_parent(suffix, false).await;
    assert!(admission.first_message.is_none());
    assert!(matches!(
        store.admit_agent(admission.clone()).await.unwrap(),
        AgentAdmissionResult::Created(_)
    ));
    (client, database, store, admission)
}

pub(in crate::store) async fn c3b_startup_fixture(
    suffix: &str,
) -> (
    Client,
    String,
    MongoSandboxStore,
    AgentAdmission,
    layer2_core::ids::AgentCommandId,
) {
    startup_fixture(suffix, false, false).await
}

pub(in crate::store) async fn c3b_native_startup_fixture(
    suffix: &str,
) -> (
    Client,
    String,
    MongoSandboxStore,
    AgentAdmission,
    layer2_core::ids::AgentCommandId,
) {
    startup_fixture(suffix, true, false).await
}

pub(in crate::store) async fn c3b_onboarding_startup_fixture(
    suffix: &str,
) -> (
    Client,
    String,
    MongoSandboxStore,
    AgentAdmission,
    layer2_core::ids::AgentCommandId,
) {
    startup_fixture(suffix, true, true).await
}

async fn startup_fixture(
    suffix: &str,
    native: bool,
    onboarding: bool,
) -> (
    Client,
    String,
    MongoSandboxStore,
    AgentAdmission,
    layer2_core::ids::AgentCommandId,
) {
    use layer2_core::budget::{BudgetPolicy, BudgetSettings, PlatformBudgetPolicy};
    let (client, database, store, mut admission) = startup_parent(suffix, native).await;
    let budget = BudgetSettings {
        enabled: true,
        platform: Some(PlatformBudgetPolicy {
            period_cap: 1_000_000,
            period_start: "2026-01-01T00:00:00Z".into(),
            period_end: "2100-01-01T00:00:00Z".into(),
            warning_percent: 80,
            stop_percent: 100,
            protected_reserve: 0,
            lag_allowance: 0,
            cloud: None,
        }),
        default_policy: Some(BudgetPolicy {
            owner_day_limit: 1000,
            turn_limit: 50,
            max_calls_per_turn: 4,
            day_timezone: "UTC".into(),
            input_token_units: 1,
            output_token_units: 1,
            max_unobserved_units: 2,
            usage_timeout_seconds: 30,
        }),
        ..BudgetSettings::default()
    };
    assert_eq!(store.budget_settings.update_one(doc! {"_id": "platform"}, doc! {
        "$set": {"settings.model_budget": mongodb::bson::serialize_to_bson(&budget).unwrap()},
    }).await.unwrap().matched_count, 1);
    admission.event_at = layer2_core::now_rfc3339();
    use layer2_core::RuntimeCapability::{Conversation, Interrupt, Usage};
    admission.capabilities =
        layer2_core::RuntimeCapabilities::new([Conversation, Interrupt, Usage]);
    if onboarding {
        admission.origin = AgentOrigin::Lifecycle {
            operation_id: "fixture-onboarding".into(),
        };
        let digest = layer2_core::profiles::content_digest(&admission.origin).unwrap();
        admission.creation_key = format!("lifecycle:{digest}");
        admission.created_by = Some(layer2_core::resource_access::ResourceActor::Human {
            subject: admission.owner.clone(),
        });
    }
    let mut first = layer2_core::sandbox::FirstMessageRecord::new(
        admission.creation_key.clone(),
        "Test first command",
        admission.event_at.clone(),
    )
    .unwrap();
    first.purpose = onboarding.then_some(layer2_core::sandbox::FirstMessagePurpose::Task);
    admission.first_message = Some(first);
    let created = store.admit_agent(admission.clone()).await.unwrap();
    assert!(matches!(created, AgentAdmissionResult::Created(_)));
    let row = store
        .agent_commands
        .find_one(doc! {"agent_id": admission.agent_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("status").ok(), Some("pending_startup"));
    let command_id = layer2_core::ids::AgentCommandId(row.get_str("_id").unwrap().to_owned());
    (client, database, store, admission, command_id)
}
