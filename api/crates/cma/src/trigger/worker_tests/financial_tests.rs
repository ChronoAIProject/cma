use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};

use layer2_core::sandbox::{
    financial_admission::{FinancialAdmissionError, RestrictionReason},
    Agent, Sandbox, SandboxOrigin, SandboxServiceError, Workspace,
};
use layer2_core::trigger_domain::{
    LaunchAuthorityClass, LaunchEffectState, LaunchResolution, LaunchState,
    ResolvedTriggerProfiles, ServiceRequirement, TriggerId, TriggerRevision, TriggerTarget,
};
use layer2_core::{AgentId, SandboxId, ServiceId, SubjectId, WorkspaceId, WorkspaceProfileId};

use super::super::worker::{
    project_sandbox_service_error, LaunchResourceDriver, LaunchResourceEffect, LaunchResourceError,
    LaunchWorker, LaunchWorkerConfig,
};
use super::fixtures_tests::{started_launch, time, FakeDriver, Harness};

struct StandingDriver {
    resources: Arc<FakeDriver>,
    decisions: Mutex<VecDeque<Result<(), FinancialAdmissionError>>>,
    attempts: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl LaunchResourceDriver for StandingDriver {
    async fn trigger_revision(
        &self,
        id: &TriggerId,
        digest: &str,
    ) -> Result<Option<TriggerRevision>, LaunchResourceError> {
        self.resources.trigger_revision(id, digest).await
    }

    async fn frozen_profiles(
        &self,
        target: &TriggerTarget,
    ) -> Result<ResolvedTriggerProfiles, LaunchResourceError> {
        self.resources.frozen_profiles(target).await
    }

    async fn orchestration_paused(&self) -> Result<bool, LaunchResourceError> {
        self.resources.orchestration_paused().await
    }

    async fn requirements(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceRequirement>, LaunchResourceError> {
        self.resources.requirements(owner, services).await
    }

    async fn sandbox(&self, id: &SandboxId) -> Result<Option<Sandbox>, LaunchResourceError> {
        self.resources.sandbox(id).await
    }

    async fn workspace(&self, id: &WorkspaceId) -> Result<Option<Workspace>, LaunchResourceError> {
        self.resources.workspace(id).await
    }

    async fn agent(&self, id: &AgentId) -> Result<Option<Agent>, LaunchResourceError> {
        self.resources.agent(id).await
    }

    async fn matching_workspace(
        &self,
        owner: &SubjectId,
        sandbox: &SandboxId,
        profile: &WorkspaceProfileId,
    ) -> Result<Option<Workspace>, LaunchResourceError> {
        self.resources
            .matching_workspace(owner, sandbox, profile)
            .await
    }

    async fn apply(&self, effect: LaunchResourceEffect) -> Result<String, LaunchResourceError> {
        if let LaunchResourceEffect::CreateSandbox { request, .. } = &effect {
            let SandboxOrigin::Trigger { launch_id } = &request.origin else {
                panic!("creation must retain the occurrence identity");
            };
            self.attempts.lock().unwrap().push(launch_id.clone());
            self.decisions
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected paid attempt")
                .map_err(|error| {
                    project_sandbox_service_error(SandboxServiceError::Financial(error))
                })?;
        }
        self.resources.apply(effect).await
    }
}

#[tokio::test]
async fn trigger_funding_outage_retains_occurrence_and_restriction_settles_it() {
    let harness = Harness::pending();
    let driver = Arc::new(StandingDriver {
        resources: harness.driver.clone(),
        decisions: Mutex::new(VecDeque::from([
            Err(FinancialAdmissionError::Unavailable),
            Err(FinancialAdmissionError::Restricted {
                reason: RestrictionReason::BufferExceeded,
                account_ref: "synthetic-account".into(),
                standing_revision: 42,
                top_up_url: "https://identity.example/billing/top-up"
                    .parse()
                    .map(Box::new)
                    .unwrap(),
            }),
            Ok(()),
        ])),
        attempts: Mutex::default(),
    });
    let worker = LaunchWorker::new(
        harness.store.clone(),
        driver.clone(),
        LaunchWorkerConfig::new("synthetic-worker"),
    );
    let first = &harness.launch_id;
    assert!(worker.run_one(first, time(1)).await.unwrap());
    let retry = harness.launch();
    let retry_effect = retry.work.effect.as_ref().unwrap();
    assert_eq!(retry_effect.state, LaunchEffectState::RecoveryRequired);
    assert_eq!(retry.work.attempts, 1);
    assert!(retry.resolution.sandbox.is_pending());
    assert!(!worker
        .run_one(first, time(1) + Duration::from_secs(1))
        .await
        .unwrap());
    assert!(worker.run_one(first, time(2)).await.unwrap());
    let refused = harness.launch();
    assert_eq!(refused.state, LaunchState::FailedTerminal);
    assert_eq!(
        refused.failure.as_ref().unwrap().code,
        "sandbox_funding_restricted"
    );
    assert!(refused.resolution.sandbox.is_pending());
    assert!(!worker.run_one(first, time(3)).await.unwrap());

    let later = started_launch(
        &harness.inputs,
        LaunchAuthorityClass::Visitor,
        LaunchResolution::pending(),
        Vec::new(),
    );
    let later_id = later.id.clone();
    harness.store.insert(later);
    assert!(worker.run_one(&later_id, time(3)).await.unwrap());
    assert!(harness
        .store
        .stored(&later_id)
        .resolution
        .sandbox
        .id()
        .is_some());
    assert_eq!(harness.driver.resource_counts(), (1, 0, 0));
    assert_eq!(
        *driver.attempts.lock().unwrap(),
        [first.to_string(), first.to_string(), later_id.to_string()]
    );
    assert_eq!(harness.launch(), refused);
}
