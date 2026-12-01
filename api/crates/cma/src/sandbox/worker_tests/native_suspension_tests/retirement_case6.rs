use super::*;

pub(crate) mod faults;
mod negatives;
mod preclose;
mod receiver_tests;
pub(super) mod records;
mod starting_worktree_cleanup;
mod support;

pub(super) use negatives::exercise_advertised_retirement;
pub(crate) use preclose::mongo::composed::{
    restart_retirement_capture_fixture, restart_retirement_fixture,
};
pub(super) use preclose::mongo::{
    controls::exercise_agent_only_process_finality, process_crash::exercise_process_loss,
    reachable_close::exercise_two_managers_at_disk_ceiling, SealedFixture as RetirementFixture,
};
pub(super) use support::{open_manager, seed_accepted_mint};

pub(crate) async fn sealed_retirement_worker(
    store: Arc<crate::store::MongoSandboxStore>,
) -> Arc<SandboxWorker> {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    harness.worker.install_sealed_retirements(store).unwrap();
    harness.worker
}

pub(crate) async fn exercise_native_retirement_finality() {
    preclose::mongo::composed::exercise_successor_settlement().await;
    faults::exercise_refused_finality().await;
    super::retirement_credentials_tests::exercise_retirement_credential_groups().await;
}
