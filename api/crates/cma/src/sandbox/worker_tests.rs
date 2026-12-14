use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use layer2_core::profiles::store::InMemoryProfileStore;
use layer2_core::profiles::{
    AgentProvider, EnvironmentVariable, ModelAccess, ProfileCapacityBounds, ProfileVisibility,
    SandboxProfile, SandboxProfileContent, SandboxProfileRef, WorkspaceLocation, WorkspaceProfile,
    WorkspaceProfileContent, WorkspaceProfileRef,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{
    PageRequest, SandboxEventStore as _, SandboxLifecycleCommand,
    SandboxLifecycleCommandStore as _, SandboxStore as _, SandboxStoreError,
    SandboxWorkerStore as _,
};
use layer2_core::sandbox::{
    AgentOperationService, CreateSandbox, DurableAgentUpdateRecorder, InMemorySandboxStore,
    Sandbox, SandboxEventKind, SandboxOrigin, SandboxPolicy, SandboxPolicySource,
    SandboxReviveCause, SandboxService, SandboxStatus, SandboxWorkState,
};
use layer2_core::{
    rfc3339_at, seconds_from_rfc3339, Authorization, Caller, Capability, SandboxId,
    SandboxProfileId, ServiceId, StoreError, SubjectId, WorkspaceProfileId,
};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::hosted::InMemoryHostedBackend;
use layer3_adapter::wire::{RequestFrame, WireOperation};
use layer3_adapter::{RuntimeHandle, SandboxAdapter};
use tokio::sync::Notify;

use crate::auth::persistence::SecretValue;

use super::credential::{CredentialError, CredentialMaterial, SandboxCredentialController};
use super::live_agents::LiveAgentRegistry;
use super::worker::{
    ProfileWorkspaceProvisioner, SandboxDependencyError, SandboxWorker, SandboxWorkerConfig,
    SandboxWorkerDependencies, CREDENTIAL_EXPIRY_MARGIN, CREDENTIAL_ROTATION_AGE,
};

mod binding_tests;
mod execution_tests;
mod funding_tests;
mod home_restore_reader_tests;
mod home_tests;
mod hot_scope_tests;
mod installing_publication_tests;
mod lifecycle_failure_clock_tests;
mod lifecycle_queue_conflict_tests;
mod lifecycle_queue_contention_tests;
mod lifecycle_queue_tests;
mod lifecycle_recovery_tests;
mod native_pool_tests;
mod native_suspension_tests;
pub(crate) use native_suspension_tests::exercise_native_retirement_finality;
pub(crate) use native_suspension_tests::exercise_runtime_update_reopen_http;
pub(crate) use native_suspension_tests::sealed_retirement_worker;
pub(super) use native_suspension_tests::{
    physical_count, runtime_image as native_fixture_image, suspend_and_lose_reply,
    FencedNativeFixture,
};
mod owned_reopen_tests;
mod pause_cancellation_tests;
mod provided_credential_tests;
mod reconciliation_tests;
mod retirement_checkpoint_tests;
#[path = "worker_tests/reviewer_boundary_diagnostics.rs"]
mod reviewer_boundary_diagnostics;
mod runtime_attachment_tests;
pub(crate) use runtime_attachment_tests::fenced_rollback::exercise_scoped_sandbox_discovery_after_lost_wake;
mod startup_hold_tests;
mod work_authority_tests;
mod workspace_adoption_tests;
mod workspace_paused_removal_tests;
mod workspace_prepare_recovery_tests;
mod workspace_retired_parent_tests;

const PROFILE_TIME: &str = "2026-09-05T00:00:00Z";

fn settle_fixture_sandbox_work(ready_at: String, sandbox: &mut Sandbox) {
    let work = &sandbox.work;
    sandbox.work = SandboxWorkState {
        authority_protocol: work.authority_protocol,
        execution: work.execution,
        prepared_installation_digest: work.prepared_installation_digest.clone(),
        retirement_credential_recovery: work.retirement_credential_recovery,
        next_fence: work.next_fence,
        ..SandboxWorkState::settled(ready_at)
    };
}

fn runtime_image() -> String {
    CodexSandboxSpec::default().deployment.image.uri
}

#[derive(Clone, Default)]
pub(crate) struct ActionLog(Arc<Mutex<Vec<String>>>);

impl ActionLog {
    fn push(&self, action: impl Into<String>) {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(action.into());
    }

    fn snapshot(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

struct MutablePolicy(Mutex<SandboxPolicy>);

#[async_trait::async_trait]
impl SandboxPolicySource for MutablePolicy {
    async fn current_sandbox_policy(&self) -> Result<SandboxPolicy, StoreError> {
        Ok(self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone())
    }
}

mod credential_fixture;
pub(crate) use credential_fixture::MemoryCredentials;
pub(super) mod harness;
pub(crate) use harness::WorkspaceRecorder;
use harness::*;
mod profile_fixtures;
pub(crate) use profile_fixtures::seed_sandbox_profile_with_capacity;
use profile_fixtures::*;
mod base_creation;
mod base_credential_rotation;
mod base_lease;
mod base_retirement;
mod retirement_credentials_tests;

async fn wait_for_outbox_due(store: &crate::store::outbox_debts::OutboxDebtStore, due: i64) -> i64 {
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let now = store.server_time_ms().await.unwrap();
            if now >= due {
                return now;
            }
            tokio::time::sleep(std::time::Duration::from_millis((due - now) as u64)).await;
        }
    })
    .await
    .expect("Mongo clock must reach the scheduled debt")
}
