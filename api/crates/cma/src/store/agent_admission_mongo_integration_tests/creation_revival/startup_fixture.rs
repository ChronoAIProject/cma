use super::*;

async fn startup_parent(suffix: &str) -> (Client, String, MongoSandboxStore, AgentAdmission) {
    let (client, database, store, mut sandbox, _, mut admission) =
        super::super::fixture(suffix).await;
    let previous = sandbox.revision;
    sandbox.revision += 1;
    let home = native_home(&sandbox.id);
    sandbox.runtime = Some(native_binding(&home));
    sandbox.lifecycle.runtime_generation_high_water = 1;
    sandbox.lifecycle.home = Some(Box::new(home));
    store.save_sandbox(previous, sandbox).await.unwrap();
    admission.event_at = layer2_core::now_rfc3339();
    (client, database, store, admission)
}

pub(in crate::store) async fn c3b_idle_startup_fixture(
    suffix: &str,
) -> (Client, String, MongoSandboxStore, AgentAdmission) {
    let (client, database, store, admission) = startup_parent(suffix).await;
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
    use layer2_core::budget::{BudgetPolicy, BudgetSettings, PlatformBudgetPolicy};
    let (client, database, store, mut admission) = startup_parent(suffix).await;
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
    admission.first_message = Some(
        layer2_core::sandbox::FirstMessageRecord::new(
            admission.creation_key.clone(),
            "Test first command",
            admission.event_at.clone(),
        )
        .unwrap(),
    );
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
