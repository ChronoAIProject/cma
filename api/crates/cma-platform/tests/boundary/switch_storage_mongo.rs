use std::sync::Mutex;

use cma_platform::{
    activity::ActivityRecord,
    runtime_switches::SwitchFailure,
    switch_storage::mongo::{
        MongoRuntimeSwitchStore, RuntimeSwitchBackend, SeedPlan, UncertainSwitchSession,
    },
};
use cma_runtime_policy::{RegistryV1, RuntimeSwitchKey, Scope, SwitchValues};
use mongodb::{Client, ClientSession, Database};

tokio::task_local! {
    static ACTIVATION: Mutex<Vec<&'static str>>;
}

struct ActivationBackend;

#[async_trait::async_trait]
impl RuntimeSwitchBackend for ActivationBackend {
    const SETTINGS: &'static str = "boundary_settings";
    const CHANGES: &'static str = "boundary_changes";
    const CHECKPOINTS: &'static str = "boundary_checkpoints";

    type UncertainSession = UnusedSession;

    async fn check_transaction_topology(database: &Database) -> Result<(), SwitchFailure> {
        ACTIVATION.with(|trace| trace.lock().unwrap().push("topology"));
        if database.name() == "standalone" {
            return Err(SwitchFailure::Unavailable);
        }
        Ok(())
    }

    async fn pending_schema(database: &Database) -> Result<usize, &'static str> {
        ACTIVATION.with(|trace| trace.lock().unwrap().push("schema"));
        match database.name() {
            "pending" => Ok(1),
            "invalid" => Err("schema drift"),
            _ => Ok(0),
        }
    }

    async fn commit(_: &mut ClientSession) -> mongodb::error::Result<()> {
        unreachable!("activation does not open a transaction")
    }

    async fn abort(_: &mut ClientSession) -> mongodb::error::Result<()> {
        unreachable!("activation does not open a transaction")
    }

    fn guard_uncertain(_: ClientSession) -> Self::UncertainSession {
        unreachable!("activation does not open a transaction")
    }

    async fn insert_activity(
        _: &Database,
        _: &ActivityRecord,
        _: i64,
    ) -> Result<(), SwitchFailure> {
        unreachable!("activation does not project Activity")
    }
}

struct UnusedSession;

impl UncertainSwitchSession for UnusedSession {
    async fn kill(&self) -> mongodb::error::Result<()> {
        unreachable!("activation does not open a session")
    }

    fn disarm(self) {
        unreachable!("activation does not open a session")
    }
}

#[tokio::test]
async fn switch_store_activation_checks_topology_before_the_schema() {
    let client = Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap();
    ACTIVATION
        .scope(Mutex::default(), async {
            for (name, refusal, calls) in [
                (
                    "standalone",
                    Some(SwitchFailure::Unavailable),
                    &["topology"][..],
                ),
                (
                    "pending",
                    Some(SwitchFailure::Malformed),
                    &["topology", "schema"],
                ),
                (
                    "invalid",
                    Some(SwitchFailure::Malformed),
                    &["topology", "schema"],
                ),
                ("ready", None, &["topology", "schema"]),
            ] {
                let result =
                    MongoRuntimeSwitchStore::<ActivationBackend>::connect(client.database(name))
                        .await;
                assert_eq!(result.err(), refusal, "{name}");
                assert_eq!(
                    ACTIVATION.with(|trace| std::mem::take(&mut *trace.lock().unwrap())),
                    calls,
                    "{name}"
                );
            }
        })
        .await;
}

#[test]
fn switch_seed_requires_complete_and_identical_replicas() {
    let defaults = RegistryV1::defaults(Scope::AgentManager);
    let mut different = defaults.clone();
    different.insert(
        RuntimeSwitchKey::SandboxDetailTimings,
        !RuntimeSwitchKey::SandboxDetailTimings.spec().default,
    );

    for replicas in [
        vec![],
        vec![SwitchValues::default()],
        vec![defaults.clone(), SwitchValues::default()],
        vec![defaults.clone(), different],
    ] {
        assert!(matches!(
            SeedPlan::dry_run(&replicas),
            Err(SwitchFailure::InvalidChange)
        ));
    }
    let plan = SeedPlan::dry_run(&[defaults.clone(), defaults.clone()]).unwrap();
    assert_eq!(plan.values(), &defaults);
}
