use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, SystemTime},
};

use cma_sandbox_ops::reconciliation_binding_holds::BindingHolds;
use cma_sandbox_ops::sandbox::{
    reconciliation_loss_observation::{
        recover_missing, scoped_binding_page, BindingPagePort, LossRecoveryStore, LossTarget,
        RegisteredLossRecovery,
    },
    reconciliation_loss_rules::StartupPage,
    reconciliation_startup::{
        apply_startup_status, BindingRecovery, CheckpointPosition, StartupCheckpointPort,
    },
    reconciliation_startup_binding::{
        recover_binding_attempt, BindingStep, ObservedBinding, StartupBindingPort,
    },
    reconciliation_startup_binding_rules::Publication,
    reconciliation_startup_inspection::inspect_retained_binding,
};
use layer2_core::{
    agent_ownership::{ScopedCursor, WorkScope},
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{
            Page as StoredPage, PageRequest, ReconciliationSandbox, SandboxRuntimeLossOutcome,
            SandboxRuntimeLossRequest, SandboxStoreError,
        },
        Sandbox, SandboxInterruptionCause,
    },
    SandboxId,
};
use layer3_adapter::{
    AdapterCapabilities, AgentOpenRequest, ConversationChannel, ConversationUpdate,
    ResourceReading, RetainedAgentSettings, RuntimeAdoptionRequest, RuntimeHandle,
    RuntimeInspection, RuntimeLifecycle, RuntimeObservation, RuntimeStatus, RuntimeTermination,
    SandboxAdapter, SandboxSpec,
};

type Page = StartupPage<ScopedCursor<String>>;

#[test]
fn startup_refresh_uses_the_exact_optional_binding_and_home() {
    use cma_sandbox_ops::sandbox::reconciliation_loss_observation::same_startup_binding;
    use layer2_core::sandbox::{SandboxHome, SandboxNativePool};
    use layer3_adapter::agent_sandbox::{NativePoolCleanup, NativePoolMember};

    let (mut original, _) = super::runtime_authority_fixture();
    original.lifecycle.suspended_runtime = original.runtime.clone().map(Box::new);
    let attachment = super::home_retirement::attachment();
    let claim = attachment
        .receipt
        .native_authority
        .as_ref()
        .unwrap()
        .claim
        .clone();
    original.lifecycle.home = Some(Box::new(SandboxHome {
        request: attachment.request,
        receipt: Some(attachment.receipt),
        released: false,
        native_pool: Some(Box::new(SandboxNativePool {
            request: claim.request.clone(),
            claim: Some(claim.clone()),
            cleaned: false,
            cleanup: Some(NativePoolCleanup {
                request: claim.request.clone(),
                claim: Some(claim),
                members: vec![
                    NativePoolMember {
                        name: "first".into(),
                        uid: "first-uid".into(),
                        pvc_uid: None,
                    },
                    NativePoolMember {
                        name: "second".into(),
                        uid: "second-uid".into(),
                        pvc_uid: Some("pvc".into()),
                    },
                ],
            }),
        })),
    }));
    let mut newer = original.clone();
    newer.revision += 1;
    assert!(same_startup_binding(&original, &newer));
    let mut different_runtime = newer.clone();
    different_runtime.runtime.as_mut().unwrap().boot_id = None;
    assert!(!same_startup_binding(&original, &different_runtime));
    let mut different_suspended = newer.clone();
    different_suspended
        .lifecycle
        .suspended_runtime
        .as_mut()
        .unwrap()
        .bound_at
        .push('0');
    assert!(!same_startup_binding(&original, &different_suspended));
    let mut released = newer.clone();
    released.lifecycle.home.as_mut().unwrap().released = true;
    assert!(!same_startup_binding(&original, &released));
    let mut reordered = newer.clone();
    reordered
        .lifecycle
        .home
        .as_mut()
        .unwrap()
        .native_pool
        .as_mut()
        .unwrap()
        .cleanup
        .as_mut()
        .unwrap()
        .members
        .reverse();
    assert!(!same_startup_binding(&original, &reordered));
    let mut absent_receipt = newer;
    absent_receipt.lifecycle.home.as_mut().unwrap().receipt = None;
    assert!(!same_startup_binding(&original, &absent_receipt));
}

#[test]
fn startup_page_rejects_duplicate_and_foreign_rows() {
    use cma_sandbox_ops::sandbox::reconciliation_checkpoint::startup_page_row;

    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        placement_revision: 8,
        buckets: &[7, 11],
    };
    assert!(startup_page_row(None, b"a", &scope, 7));
    assert!(startup_page_row(Some(b"a"), b"ab", &scope, 11));
    assert!(!startup_page_row(Some(b"a"), b"a", &scope, 7));
    assert!(!startup_page_row(Some(b"ab"), b"a", &scope, 7));
    assert!(!startup_page_row(Some(b"a"), b"b", &scope, 8));
}

#[test]
fn startup_page_requires_the_actual_final_cursor() {
    use cma_sandbox_ops::sandbox::reconciliation_checkpoint::startup_page_end;

    assert!(startup_page_end(0, 1, Some("previous"), None));
    assert!(!startup_page_end(0, 1, Some("previous"), Some("previous")));
    assert!(startup_page_end(1, 1, Some("last"), Some("last")));
    assert!(!startup_page_end(1, 1, Some("last"), Some("other")));
    assert!(!startup_page_end(2, 1, Some("last"), None));
}

#[test]
fn startup_page_validates_the_returned_rows_before_the_continuation() {
    use cma_sandbox_ops::sandbox::reconciliation_loss_observation::validate_startup_page;
    use layer2_core::{
        sandbox::store::{Page, PageRequest},
        sandbox_shard_id,
    };

    let (sandbox, _) = super::runtime_authority_fixture();
    let id = sandbox.id.to_string();
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        placement_revision: 8,
        buckets: &[sandbox_shard_id(&id)],
    };
    let request = PageRequest::new(1, None).unwrap();
    let mut page = Page {
        items: vec![sandbox.clone()],
        next: Some(id.clone()),
    };
    validate_startup_page(&scope, &request, &page).unwrap();
    page.next = Some("other".into());
    let duplicate = PageRequest::new(1, Some(id)).unwrap();
    assert!(matches!(
        validate_startup_page(&scope, &duplicate, &page),
        Err(SandboxStoreError::Corrupt(detail))
            if detail == "startup binding page disagrees with its current shard scope"
    ));
    assert!(matches!(
        validate_startup_page(&scope, &request, &page),
        Err(SandboxStoreError::Corrupt(detail))
            if detail == "startup binding page did not advance completely"
    ));
    let mut malformed = sandbox;
    malformed.name.clear();
    let error = malformed.validate().unwrap_err().to_string();
    page.items = vec![malformed];
    assert!(matches!(
        validate_startup_page(&scope, &request, &page),
        Err(SandboxStoreError::Corrupt(detail)) if detail == error
    ));
}

#[test]
fn startup_scope_requires_the_same_ordered_assignment() {
    use cma_sandbox_ops::sandbox::reconciliation_checkpoint::same_scope;

    let current = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        placement_revision: 8,
        buckets: &[7, 9],
    };
    let changed = WorkScope {
        buckets: &[7, 11],
        ..current
    };
    let reordered = WorkScope {
        buckets: &[9, 7],
        ..current
    };
    let reduced = WorkScope {
        buckets: &[7],
        ..current
    };
    assert!(same_scope(&current, &current));
    assert!(!same_scope(&current, &changed));
    assert!(!same_scope(&current, &reordered));
    assert!(!same_scope(&current, &reduced));
    assert!(!same_scope(
        &current,
        &WorkScope {
            placement_revision: 9,
            ..current
        }
    ));
    assert!(!same_scope(
        &current,
        &WorkScope {
            protocol: 2,
            ..current
        }
    ));
    assert!(!same_scope(
        &current,
        &WorkScope {
            member_instance_id: "other",
            ..current
        }
    ));
}

#[test]
fn startup_page_uses_only_the_contiguous_settled_prefix() {
    use cma_sandbox_ops::sandbox::reconciliation_loss_rules::{
        startup_page_progress, StartupPageProgress,
    };

    for (current, error, items, prefix, deferred, expected) in [
        (false, Some(7), 5, 3, 0, StartupPageProgress::AuthorityLost),
        (true, Some(7), 5, 0, 1, StartupPageProgress::Error(7)),
        (true, None, 5, 3, 1, StartupPageProgress::Retry),
        (true, None, 5, 0, 0, StartupPageProgress::Retry),
        (true, None, 5, 1, 0, StartupPageProgress::ContinueAt(0)),
        (true, None, 5, 3, 0, StartupPageProgress::ContinueAt(2)),
        (
            true,
            None,
            5,
            5,
            0,
            StartupPageProgress::Finished(Some("next")),
        ),
        (
            true,
            None,
            0,
            0,
            0,
            StartupPageProgress::Finished(Some("next")),
        ),
    ] {
        assert_eq!(
            startup_page_progress(current, error, items, prefix, deferred, Some("next")),
            expected
        );
    }
    assert_eq!(
        startup_page_progress::<&str, u64>(true, None, 0, 0, 0, None),
        StartupPageProgress::Finished(None)
    );
}

#[test]
fn startup_checkpoint_requires_a_strictly_later_current_cursor() {
    use cma_sandbox_ops::sandbox::reconciliation_checkpoint::{
        advance_checkpoint, checkpoint_written,
    };
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        buckets: &[],
        placement_revision: 8,
    };
    let cursor = |placement_revision, after| {
        Some(ScopedCursor {
            placement_revision,
            after,
        })
    };
    let current = || cursor(8, b"a" as &[u8]);
    assert!(advance_checkpoint(&scope, None, None));
    assert!(advance_checkpoint(&scope, current(), None));
    assert!(advance_checkpoint(&scope, None, current()));
    assert!(advance_checkpoint(&scope, current(), cursor(8, b"ab")));
    assert!(advance_checkpoint(
        &scope,
        current(),
        cursor(8, "é".as_bytes())
    ));
    assert!(!advance_checkpoint(&scope, current(), current()));
    assert!(!advance_checkpoint(&scope, current(), cursor(8, b"")));
    assert!(!advance_checkpoint(&scope, cursor(8, b"ab"), current()));
    assert!(!advance_checkpoint(&scope, cursor(7, b"a"), None));
    assert!(!advance_checkpoint(&scope, None, cursor(9, b"ab")));
    assert!(!checkpoint_written(0));
    assert!(checkpoint_written(1));
    assert!(!checkpoint_written(2));
}

#[test]
fn startup_checkpoint_restarts_an_old_placement_and_rejects_future_positions() {
    use cma_sandbox_ops::sandbox::reconciliation_checkpoint::{
        read_checkpoint, CheckpointRead, StoredPosition,
    };
    for position in [
        StoredPosition::Invalid,
        StoredPosition::Null,
        StoredPosition::Text(""),
        StoredPosition::Text("first"),
    ] {
        assert!(matches!(
            read_checkpoint(7, 8, position),
            CheckpointRead::Beginning
        ));
    }
    assert!(matches!(
        read_checkpoint(9, 8, StoredPosition::Null),
        CheckpointRead::Conflict
    ));
    for position in [StoredPosition::Invalid, StoredPosition::Text("")] {
        assert!(matches!(
            read_checkpoint(8, 8, position),
            CheckpointRead::Corrupt
        ));
    }
    assert!(matches!(
        read_checkpoint(8, 8, StoredPosition::Null),
        CheckpointRead::Complete
    ));
    assert!(matches!(
        read_checkpoint(8, 8, StoredPosition::Text("  cursor  ")),
        CheckpointRead::After("  cursor  ")
    ));
}

#[test]
fn startup_inspection_preserves_classified_and_unclassified_errors() {
    use cma_sandbox_ops::{
        review_rules::StartupFailure,
        sandbox::reconciliation_startup_binding_rules::{
            startup_inspection_effect, BindingInspection, InspectionEffect,
        },
    };

    for (observed, failure, effect) in [
        (
            BindingInspection::WithStatus,
            None,
            InspectionEffect::Proceed,
        ),
        (
            BindingInspection::WithoutStatus,
            None,
            InspectionEffect::Refused,
        ),
        (BindingInspection::Missing, None, InspectionEffect::Raced),
        (BindingInspection::Conflict, None, InspectionEffect::Raced),
        (
            BindingInspection::Unavailable,
            None,
            InspectionEffect::Propagate,
        ),
        (
            BindingInspection::OtherError,
            None,
            InspectionEffect::Propagate,
        ),
        (
            BindingInspection::Unavailable,
            Some(StartupFailure::Unavailable),
            InspectionEffect::Unavailable,
        ),
        (
            BindingInspection::Unavailable,
            Some(StartupFailure::NativeHomeIdentity),
            InspectionEffect::Refused,
        ),
    ] {
        assert_eq!(startup_inspection_effect(observed, failure), effect);
    }
}

#[test]
fn startup_publication_wakes_only_after_the_confirmed_write() {
    use cma_sandbox_ops::sandbox::reconciliation_startup_binding_rules::{
        startup_publication_effect, BindingPublication, Publication,
    };

    for (outcome, effect) in [
        (Publication::Published, BindingPublication::WakeAndSettle),
        (Publication::AlreadyObserved, BindingPublication::Settle),
        (Publication::Superseded, BindingPublication::Conflict),
        (Publication::StaleFence, BindingPublication::Conflict),
    ] {
        assert_eq!(startup_publication_effect(outcome), effect);
    }
}

#[test]
fn startup_inspection_requires_the_recorded_positive_generation() {
    use cma_sandbox_ops::sandbox::reconciliation_startup_binding_rules::startup_inspection_generation;

    assert!(startup_inspection_generation(Some(7), 7));
    assert!(!startup_inspection_generation(Some(7), 8));
    assert!(!startup_inspection_generation(None, 7));
    assert!(!startup_inspection_generation(Some(0), 0));
}

#[test]
fn startup_inspection_refuses_a_foreign_image() {
    use cma_sandbox_ops::sandbox::reconciliation_startup_binding_rules::startup_inspection_matches;

    let expected = ("sandbox", "runtime", 7, "expected");
    assert!(startup_inspection_matches(expected, expected, true));
    for foreign in [
        ("other-sandbox", "runtime", 7, "expected"),
        ("sandbox", "other-runtime", 7, "expected"),
        ("sandbox", "runtime", 8, "expected"),
        ("sandbox", "runtime", 7, "foreign"),
    ] {
        assert!(!startup_inspection_matches(expected, foreign, true));
    }
    assert!(!startup_inspection_matches(expected, expected, false));
}

#[test]
fn startup_replaced_process_requires_the_exact_optional_lease() {
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_sandbox_ops::sandbox::reconciliation_startup_binding_rules::startup_observed_lease_matches;

    let lease = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::ReviveSandbox,
        "owner".into(),
        1,
    )
    .unwrap();
    let renewed = lease.renew(2).unwrap();
    assert!(renewed.renews(&lease));
    assert!(!startup_observed_lease_matches(
        Some(&lease),
        Some(&renewed)
    ));
    assert!(startup_observed_lease_matches(Some(&lease), Some(&lease)));
    assert!(startup_observed_lease_matches(None, None));
    assert!(!startup_observed_lease_matches(Some(&lease), None));
    assert!(!startup_observed_lease_matches(None, Some(&lease)));

    let mut wire = serde_json::to_value(&lease).unwrap();
    wire["admitted_fence"] = serde_json::json!(lease.op_fence);
    let explicit_origin: ActiveOpLease = serde_json::from_value(wire).unwrap();
    assert_eq!(
        lease.originating_fence(),
        explicit_origin.originating_fence()
    );
    assert!(!startup_observed_lease_matches(
        Some(&lease),
        Some(&explicit_origin)
    ));
}

struct PageRecorder {
    startup: Mutex<VecDeque<Result<Page, SandboxStoreError>>>,
    seen: Mutex<Vec<(bool, Option<ScopedCursor<String>>)>>,
}

#[async_trait::async_trait]
impl BindingPagePort for PageRecorder {
    async fn advance_startup_recovery(&self) -> Result<Page, SandboxStoreError> {
        self.seen.lock().unwrap().push((true, None));
        self.startup.lock().unwrap().pop_front().unwrap()
    }

    async fn recover_binding_page(
        &self,
        cursor: Option<&ScopedCursor<String>>,
    ) -> Result<Page, SandboxStoreError> {
        self.seen.lock().unwrap().push((
            false,
            cursor.map(|cursor| ScopedCursor {
                placement_revision: cursor.placement_revision,
                after: cursor.after.clone(),
            }),
        ));
        Ok(StartupPage::Settled { next: None })
    }
}

#[tokio::test]
async fn startup_page_preserves_cursor_and_records_only_final_settlement() {
    let cursor = || ScopedCursor {
        placement_revision: 19,
        after: "next-sandbox".into(),
    };
    let port = PageRecorder {
        startup: Mutex::new(VecDeque::from([
            Ok(StartupPage::Settled {
                next: Some(cursor()),
            }),
            Ok(StartupPage::Retry),
            Ok(StartupPage::AuthorityLost),
            Err(SandboxStoreError::Conflict),
            Ok(StartupPage::Settled { next: None }),
        ])),
        seen: Mutex::new(Vec::new()),
    };
    let startup_revision = Mutex::new(Some(17));

    let first = scoped_binding_page(&port, &startup_revision, 19, true, Some(&cursor()))
        .await
        .unwrap();
    assert!(matches!(first, StartupPage::Settled { next: Some(next) } if next == cursor()));
    assert_eq!(*startup_revision.lock().unwrap(), Some(17));
    let retry = scoped_binding_page(&port, &startup_revision, 19, true, None)
        .await
        .unwrap();
    assert!(matches!(retry, StartupPage::Retry));
    assert_eq!(*startup_revision.lock().unwrap(), Some(17));
    let lost = scoped_binding_page(&port, &startup_revision, 19, true, None)
        .await
        .unwrap();
    assert!(matches!(lost, StartupPage::AuthorityLost));
    assert_eq!(*startup_revision.lock().unwrap(), Some(17));
    let refused = scoped_binding_page(&port, &startup_revision, 19, true, None).await;
    assert!(matches!(refused, Err(SandboxStoreError::Conflict)));
    assert_eq!(*startup_revision.lock().unwrap(), Some(17));
    let done = scoped_binding_page(&port, &startup_revision, 19, true, None)
        .await
        .unwrap();
    assert!(matches!(done, StartupPage::Settled { next: None }));
    assert_eq!(*startup_revision.lock().unwrap(), Some(19));

    scoped_binding_page(&port, &startup_revision, 19, true, Some(&cursor()))
        .await
        .unwrap();
    scoped_binding_page(&port, &startup_revision, 20, false, None)
        .await
        .unwrap();
    assert_eq!(*startup_revision.lock().unwrap(), Some(19));
    assert_eq!(
        *port.seen.lock().unwrap(),
        [
            (true, None),
            (true, None),
            (true, None),
            (true, None),
            (true, None),
            (false, Some(cursor())),
            (false, None)
        ],
    );
}

#[derive(Debug, PartialEq, Eq)]
enum LossCall {
    Headroom(Vec<RuntimeHandle>),
    Recover(SandboxId),
    Inspect(RuntimeHandle, u64, String, Option<String>),
    Termination(RuntimeHandle),
    BindingLease,
    BindingRead(SandboxId),
    BindingPublish,
    BindingWake(SandboxId),
    CheckpointRead(u64),
    CheckpointWrite(u64, Option<String>, Option<String>),
    Discover(u64, u16, Option<String>),
    Placement(SandboxId),
    Fallback(Box<SandboxRuntimeLossRequest>),
    Registered(Box<SandboxRuntimeLossRequest>, u64),
}

struct LossRecorder {
    seen: Mutex<Vec<LossCall>>,
    current: bool,
    inspection_delay: Duration,
    fallback_delay: Duration,
    foreign_image: bool,
    status: Option<RuntimeStatus>,
    refuse_home: bool,
    headroom: Option<usize>,
}

#[async_trait::async_trait]
impl cma_sandbox_ops::sandbox::reconciliation_loss_observation::StartupBindingAttempt
    for LossRecorder
{
    fn current(&self) -> bool {
        self.current
    }

    async fn recover(
        &self,
        _scope: &WorkScope<'_>,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Result<bool, SandboxStoreError> {
        self.seen
            .lock()
            .unwrap()
            .push(LossCall::Recover(sandbox.id.clone()));
        Ok(true)
    }
}

#[async_trait::async_trait]
impl LossRecoveryStore for LossRecorder {
    fn check_current_sandbox(&self, id: &SandboxId) -> Result<(), SandboxStoreError> {
        self.seen
            .lock()
            .unwrap()
            .push(LossCall::Placement(id.clone()));
        if self.current {
            Ok(())
        } else {
            Err(SandboxStoreError::Conflict)
        }
    }

    async fn recover_runtime_loss(
        &self,
        request: SandboxRuntimeLossRequest,
    ) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError> {
        self.seen
            .lock()
            .unwrap()
            .push(LossCall::Fallback(Box::new(request)));
        if !self.fallback_delay.is_zero() {
            tokio::time::sleep(self.fallback_delay).await;
        }
        Ok(SandboxRuntimeLossOutcome::Superseded)
    }
}

#[async_trait::async_trait]
impl RegisteredLossRecovery for LossRecorder {
    async fn recover_registered_runtime_loss(
        &self,
        request: SandboxRuntimeLossRequest,
        scope: &WorkScope<'_>,
    ) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError> {
        self.seen.lock().unwrap().push(LossCall::Registered(
            Box::new(request),
            scope.placement_revision,
        ));
        Ok(SandboxRuntimeLossOutcome::Failed)
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for LossRecorder {
    fn startup_binding_headroom(&self, handles: &[RuntimeHandle]) -> Option<usize> {
        self.seen
            .lock()
            .unwrap()
            .push(LossCall::Headroom(handles.to_vec()));
        self.headroom
    }

    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    async fn inspect_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<Option<RuntimeInspection>> {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
        use sha2::{Digest, Sha256};

        self.seen.lock().unwrap().push(LossCall::Inspect(
            request.handle.clone(),
            request.generation,
            request.spec.sandbox_id.clone(),
            request.expected_image.clone(),
        ));
        if self.refuse_home {
            return Err(layer3_adapter::AdapterError::Rejected(
                "native home identity changed or disappeared".into(),
            ));
        }
        let image = if self.foreign_image {
            "foreign-fixture-image"
        } else {
            request.expected_image.as_deref().unwrap()
        };
        Ok(Some(RuntimeInspection {
            observation: RuntimeObservation {
                sandbox_id: request.spec.sandbox_id.clone(),
                handle: request.handle.clone(),
                generation: request.generation,
                image_sha256: URL_SAFE_NO_PAD.encode(Sha256::digest(image.as_bytes())),
                spec_fingerprint: "fixture-spec".into(),
                runtime_contract: layer3_adapter::RUNTIME_CONTRACT_VERSION.to_string(),
                lifecycle: RuntimeLifecycle {
                    state: "Running".into(),
                    reason: None,
                },
            },
            status: self.status.clone(),
        }))
    }

    async fn runtime_termination(
        &self,
        handle: &RuntimeHandle,
    ) -> layer3_adapter::Result<Option<RuntimeTermination>> {
        self.seen
            .lock()
            .unwrap()
            .push(LossCall::Termination(handle.clone()));
        if !self.inspection_delay.is_zero() {
            tokio::time::sleep(self.inspection_delay).await;
        }
        Ok(None)
    }

    async fn provision(&self, _: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("loss observation cannot provision")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _: RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        panic!("loss observation cannot reconnect")
    }

    async fn resources(&self, _: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
        panic!("loss observation cannot read usage")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("loss observation cannot tear down")
    }
}

#[test]
fn startup_binding_requires_headroom_for_every_independent_handle() {
    use cma_sandbox_ops::reconciliation_startup_targets::binding_concurrency;

    let (first, _) = super::runtime_authority_fixture();
    let mut second = first.clone();
    second.id = SandboxId("second".into());
    second.lifecycle.home = None;
    second.runtime.as_mut().unwrap().runtime_id = "second-handle".into();
    for (headroom, limit) in [(None, 1), (Some(1), 1), (Some(2), 8), (Some(3), 8)] {
        let port = LossRecorder {
            seen: Mutex::new(Vec::new()),
            current: true,
            inspection_delay: Duration::ZERO,
            fallback_delay: Duration::ZERO,
            foreign_image: false,
            status: None,
            refuse_home: false,
            headroom,
        };
        assert_eq!(binding_concurrency(&port, [&first, &first].into_iter()), 1);
        assert!(port.seen.lock().unwrap().is_empty());
        assert_eq!(
            binding_concurrency(&port, [&first, &second].into_iter()),
            limit
        );
        assert_eq!(
            *port.seen.lock().unwrap(),
            [LossCall::Headroom(vec![
                RuntimeHandle::new("runtime-old"),
                RuntimeHandle::new("second-handle"),
            ])]
        );
    }
}

#[tokio::test]
async fn startup_page_validates_before_headroom_and_recovery() {
    use cma_sandbox_ops::sandbox::reconciliation_loss_observation::settle_startup_page;
    use layer2_core::{
        sandbox::store::{Page as StoredPage, PageRequest},
        sandbox_shard_id,
    };

    let (sandbox, _) = super::runtime_authority_fixture();
    let id = sandbox.id.to_string();
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        placement_revision: 8,
        buckets: &[sandbox_shard_id(&id)],
    };
    let port = LossRecorder {
        seen: Mutex::new(Vec::new()),
        current: true,
        inspection_delay: Duration::ZERO,
        fallback_delay: Duration::ZERO,
        foreign_image: false,
        status: None,
        refuse_home: false,
        headroom: Some(1),
    };
    let request = PageRequest::new(1, None).unwrap();
    let holds = BindingHolds::default();
    let malformed = async {
        Ok(StoredPage {
            items: vec![sandbox.clone()],
            next: Some("foreign".into()),
        })
    };
    assert!(matches!(
        settle_startup_page(&port, &holds, &scope, &request, malformed, &port).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert!(port.seen.lock().unwrap().is_empty());

    let exact = async {
        Ok(StoredPage {
            items: vec![sandbox.clone()],
            next: Some(id.clone()),
        })
    };
    let result = settle_startup_page(&port, &holds, &scope, &request, exact, &port)
        .await
        .unwrap();
    assert!(matches!(
        result,
        StartupPage::Settled { next: Some(cursor) }
            if cursor.placement_revision == scope.placement_revision && cursor.after == id
    ));
    assert_eq!(
        *port.seen.lock().unwrap(),
        [
            LossCall::Headroom(vec![RuntimeHandle::new("runtime-old")]),
            LossCall::Recover(sandbox.id),
        ]
    );
}

#[tokio::test]
async fn retained_inspection_uses_the_admitted_request_and_refuses_the_foreign_image() {
    let (sandbox, _) = super::runtime_authority_fixture();
    let binding = sandbox.runtime.as_ref().unwrap();
    let generation = binding.provision_generation.unwrap();
    let holds = BindingHolds::default();
    let _hold = holds.begin(&sandbox, &[]).unwrap();
    let port = LossRecorder {
        seen: Mutex::new(Vec::new()),
        current: true,
        inspection_delay: Duration::ZERO,
        fallback_delay: Duration::ZERO,
        foreign_image: true,
        status: None,
        refuse_home: false,
        headroom: None,
    };
    let unexpected_error =
        |error| async move { panic!("unexpected provider error after inspection: {error}") };
    assert!(
        inspect_retained_binding(&port, &holds, &sandbox, "fixture", 0, unexpected_error)
            .await
            .unwrap()
            .is_none()
    );
    assert!(port.seen.lock().unwrap().is_empty());

    assert!(matches!(
        inspect_retained_binding(
            &port,
            &holds,
            &sandbox,
            "fixture",
            generation,
            unexpected_error
        )
        .await,
        Err(SandboxStoreError::Conflict)
    ));
    assert!(holds.contains(sandbox.id.as_str()));
    assert_eq!(
        *port.seen.lock().unwrap(),
        [LossCall::Inspect(
            RuntimeHandle::new(binding.runtime_id.clone()),
            generation,
            sandbox.id.to_string(),
            Some(binding.runtime_version.clone())
        )]
    );

    let exact = LossRecorder {
        foreign_image: false,
        ..port
    };
    assert!(inspect_retained_binding(
        &exact,
        &holds,
        &sandbox,
        "fixture",
        generation,
        unexpected_error
    )
    .await
    .unwrap()
    .is_some());
}

#[tokio::test]
async fn loss_checks_placement_before_writing_the_original_observation() {
    let (mut sandbox, _) = super::runtime_authority_fixture();
    let native = "agent-sandbox:bound";
    sandbox.runtime.as_mut().unwrap().runtime_id = native.into();
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let scope = WorkScope {
        member_instance_id: "fixture-member",
        protocol: 1,
        buckets: &[],
        placement_revision: 19,
    };
    let port = LossRecorder {
        seen: Mutex::new(Vec::new()),
        current: true,
        inspection_delay: Duration::ZERO,
        fallback_delay: Duration::ZERO,
        foreign_image: false,
        status: None,
        refuse_home: false,
        headroom: None,
    };
    let target = || LossTarget {
        sandbox: &sandbox,
        lease: None,
        observed_at: at,
    };
    let expected = SandboxRuntimeLossRequest {
        sandbox_id: sandbox.id.clone(),
        expected_revision: sandbox.revision,
        expected_runtime: sandbox.runtime.clone(),
        expected_lease: None,
        retain_runtime: true,
        native_retirement_finality: false,
        interruption_cause: SandboxInterruptionCause::RuntimeUnavailable,
        observed_at: layer2_core::rfc3339_at(at),
    };

    assert!(
        recover_missing(&port, &port, Some((&port, true)), target(), &scope)
            .await
            .unwrap()
    );
    assert!(
        !recover_missing(&port, &port, Some((&port, false)), target(), &scope)
            .await
            .unwrap()
    );
    assert_eq!(
        *port.seen.lock().unwrap(),
        [
            LossCall::Termination(RuntimeHandle::new(native)),
            LossCall::Placement(sandbox.id.clone()),
            LossCall::Registered(Box::new(expected.clone()), 19),
            LossCall::Termination(RuntimeHandle::new(native)),
            LossCall::Placement(sandbox.id.clone()),
            LossCall::Fallback(Box::new(expected)),
        ],
    );

    let stale = LossRecorder {
        seen: Mutex::new(Vec::new()),
        current: false,
        inspection_delay: Duration::ZERO,
        fallback_delay: Duration::ZERO,
        foreign_image: false,
        status: None,
        refuse_home: false,
        headroom: None,
    };
    assert!(matches!(
        recover_missing(&stale, &stale, Some((&stale, true)), target(), &scope).await,
        Err(SandboxStoreError::Conflict),
    ));
    assert_eq!(
        *stale.seen.lock().unwrap(),
        [
            LossCall::Termination(RuntimeHandle::new(native)),
            LossCall::Placement(sandbox.id)
        ],
    );
}

#[tokio::test(start_paused = true)]
async fn loss_fallback_deadline_includes_the_provider_observation() {
    let (sandbox, _) = super::runtime_authority_fixture();
    let scope = WorkScope {
        member_instance_id: "fixture-member",
        protocol: 1,
        buckets: &[],
        placement_revision: 19,
    };
    let port = LossRecorder {
        seen: Mutex::new(Vec::new()),
        current: true,
        inspection_delay: Duration::from_secs(1),
        fallback_delay: Duration::from_secs(8),
        foreign_image: false,
        status: None,
        refuse_home: false,
        headroom: None,
    };
    let started = tokio::time::Instant::now();
    let result = recover_missing(
        &port,
        &port,
        None,
        LossTarget {
            sandbox: &sandbox,
            lease: None,
            observed_at: SystemTime::UNIX_EPOCH,
        },
        &scope,
    )
    .await;
    assert!(matches!(
        result,
        Err(SandboxStoreError::Unavailable(message))
            if message == "startup replaced runtime recovery deadline exceeded",
    ));
    assert_eq!(started.elapsed(), Duration::from_secs(5));
    assert!(matches!(
        port.seen.lock().unwrap().as_slice(),
        [LossCall::Termination(_), LossCall::Placement(_), LossCall::Fallback(request)]
            if !request.retain_runtime,
    ));
}

#[test]
fn startup_binding_route_preserves_page_branches() {
    use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus};
    use cma_sandbox_ops::sandbox::reconciliation_startup_binding_rules::{
        startup_binding_route, BindingRoute,
    };

    for (status, runtime, operation, expected) in [
        (
            SandboxStatus::Rotating,
            false,
            Some(MajorOpKind::UpdateSandboxImage),
            BindingRoute::RetireHold,
        ),
        (
            SandboxStatus::Rotating,
            true,
            Some(MajorOpKind::UpdateSandboxImage),
            BindingRoute::KeepImageHold,
        ),
        (
            SandboxStatus::Rotating,
            true,
            Some(MajorOpKind::ReviveSandbox),
            BindingRoute::Inspect,
        ),
        (
            SandboxStatus::Reviving,
            false,
            None,
            BindingRoute::ResumeRevive,
        ),
        (
            SandboxStatus::Paused,
            false,
            None,
            BindingRoute::AdmitRevive,
        ),
        (
            SandboxStatus::Retiring,
            true,
            None,
            BindingRoute::RetireHold,
        ),
        (SandboxStatus::Reviving, true, None, BindingRoute::Inspect),
    ] {
        assert_eq!(startup_binding_route(status, runtime, operation), expected);
    }
}

struct BindingRecorder<'a> {
    adapter: &'a LossRecorder,
    sandbox: &'a Sandbox,
    lease: &'a ActiveOpLease,
    publication: Mutex<Option<Publication>>,
    durable: Mutex<Option<Result<ReconciliationSandbox, SandboxStoreError>>>,
    discovery: Mutex<Option<StoredPage<Sandbox>>>,
    placement_revision: u64,
}

#[async_trait::async_trait]
impl StartupBindingPort for BindingRecorder<'_> {
    fn current(&self) -> bool {
        self.adapter.current
    }

    async fn discover(
        &self,
        scope: &WorkScope<'_>,
        request: &ScopedCursor<PageRequest>,
    ) -> Result<StoredPage<Sandbox>, SandboxStoreError> {
        assert_eq!(scope.placement_revision, request.placement_revision);
        self.adapter.seen.lock().unwrap().push(LossCall::Discover(
            request.placement_revision,
            request.after.limit,
            request.after.cursor.clone(),
        ));
        Ok(self
            .discovery
            .lock()
            .unwrap()
            .take()
            .expect("one discovery"))
    }

    async fn resume_revive(
        &self,
        _: &WorkScope<'_>,
        _: &Sandbox,
    ) -> Result<bool, SandboxStoreError> {
        panic!("the fixture already has a retained runtime")
    }

    async fn admit_revive(
        &self,
        _: &WorkScope<'_>,
        _: &Sandbox,
    ) -> Result<bool, SandboxStoreError> {
        panic!("the fixture already has a retained runtime")
    }

    async fn observed_lease(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        assert_eq!(scope.placement_revision, self.placement_revision);
        assert!(std::ptr::eq(sandbox, self.sandbox));
        self.adapter
            .seen
            .lock()
            .unwrap()
            .push(LossCall::BindingLease);
        Ok(Some(self.lease.clone()))
    }

    async fn durable_binding(
        &self,
        id: &SandboxId,
    ) -> Result<ReconciliationSandbox, SandboxStoreError> {
        self.adapter
            .seen
            .lock()
            .unwrap()
            .push(LossCall::BindingRead(id.clone()));
        self.durable
            .lock()
            .unwrap()
            .take()
            .expect("one requested durable read")
    }

    async fn recover_missing(
        &self,
        _: &WorkScope<'_>,
        _: ObservedBinding<'_>,
    ) -> Result<bool, SandboxStoreError> {
        panic!("the provider returned the original process")
    }

    async fn publish(
        &self,
        scope: &WorkScope<'_>,
        observation: ObservedBinding<'_>,
    ) -> Result<Publication, SandboxStoreError> {
        assert_eq!(scope.placement_revision, self.placement_revision);
        assert!(std::ptr::eq(observation.sandbox, self.sandbox));
        assert_eq!(observation.lease, Some(self.lease));
        assert_eq!(
            Some(observation.generation),
            self.sandbox.runtime.as_ref().unwrap().provision_generation
        );
        assert_eq!(Some(observation.status), self.adapter.status.as_ref());
        self.adapter
            .seen
            .lock()
            .unwrap()
            .push(LossCall::BindingPublish);
        Ok(self
            .publication
            .lock()
            .unwrap()
            .take()
            .expect("one publication"))
    }

    fn wake_sandbox(&self, id: &SandboxId) {
        self.adapter
            .seen
            .lock()
            .unwrap()
            .push(LossCall::BindingWake(id.clone()));
    }
}

#[tokio::test]
async fn startup_binding_attempt_uses_original_row_and_fenced_lease() {
    use cma_sandbox_domain::lease::MajorOpKind;

    let (mut sandbox, status) = super::runtime_authority_fixture();
    let lease = ActiveOpLease::successor(
        None,
        "binding-op".into(),
        MajorOpKind::ReviveSandbox,
        "member".into(),
        1,
    )
    .unwrap();
    sandbox.hydrate_operation_lease(Some(lease.clone()));
    let binding = sandbox.runtime.as_ref().unwrap();
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        buckets: &[],
        placement_revision: 8,
    };
    for (current, publication, step, wakes) in [
        (true, Publication::Published, BindingStep::Settled, true),
        (
            true,
            Publication::AlreadyObserved,
            BindingStep::Settled,
            false,
        ),
        (
            true,
            Publication::StaleFence,
            BindingStep::RevisionConflict {
                from_publication: true,
            },
            false,
        ),
        (
            false,
            Publication::Published,
            BindingStep::AuthorityLost,
            false,
        ),
    ] {
        let adapter = LossRecorder {
            seen: Mutex::new(Vec::new()),
            current,
            inspection_delay: Duration::ZERO,
            fallback_delay: Duration::ZERO,
            foreign_image: false,
            status: Some(status.clone()),
            refuse_home: false,
            headroom: None,
        };
        let port = BindingRecorder {
            adapter: &adapter,
            sandbox: &sandbox,
            lease: &lease,
            publication: Mutex::new(Some(publication)),
            durable: Mutex::new(None),
            discovery: Mutex::new(None),
            placement_revision: scope.placement_revision,
        };
        let holds = BindingHolds::default();
        let mut hold = None;
        assert_eq!(
            recover_binding_attempt(
                &adapter, &holds, "fixture", &scope, &port, &sandbox, &mut hold
            )
            .await
            .unwrap(),
            step,
        );
        let mut expected = Vec::new();
        if current {
            expected.extend([
                LossCall::BindingLease,
                LossCall::Inspect(
                    RuntimeHandle::new(&binding.runtime_id),
                    status.generation,
                    sandbox.id.to_string(),
                    Some(binding.runtime_version.clone()),
                ),
                LossCall::BindingPublish,
            ]);
        }
        if wakes {
            expected.push(LossCall::BindingWake(sandbox.id.clone()));
        }
        assert_eq!(*adapter.seen.lock().unwrap(), expected);
    }
}

#[tokio::test]
async fn startup_native_refusal_uses_the_original_durable_revision() {
    use cma_sandbox_domain::lease::MajorOpKind;
    use cma_sandbox_ops::sandbox::reconciliation_startup_binding_rules::{
        startup_native_refusal, NativeBindingRead, NativeRefusal,
    };
    use layer2_core::binding_diagnostics::HoldReason;

    let (sandbox, _) = super::runtime_authority_fixture();
    let lease = ActiveOpLease::successor(
        None,
        "binding-op".into(),
        MajorOpKind::ReviveSandbox,
        "member".into(),
        1,
    )
    .unwrap();
    let binding = sandbox.runtime.as_ref().unwrap();
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        buckets: &[],
        placement_revision: 8,
    };
    assert_eq!(
        startup_native_refusal(7, NativeBindingRead::Present(7)),
        NativeRefusal::KeepProviderRefusal
    );
    assert_eq!(
        startup_native_refusal(7, NativeBindingRead::Present(8)),
        NativeRefusal::CompareRetainedBinding
    );
    assert_eq!(
        startup_native_refusal(7, NativeBindingRead::Quarantined),
        NativeRefusal::Conflict
    );

    let mut equal_changed = sandbox.clone();
    equal_changed.runtime.as_mut().unwrap().runtime_id = "different".into();
    let mut newer_changed = equal_changed.clone();
    newer_changed.revision += 1;
    let mut newer_same = sandbox.clone();
    newer_same.revision += 1;
    for (durable, reason) in [
        (
            Ok(ReconciliationSandbox::Missing),
            Some(HoldReason::Refused),
        ),
        (
            Ok(ReconciliationSandbox::Present(Box::new(equal_changed))),
            Some(HoldReason::Refused),
        ),
        (
            Ok(ReconciliationSandbox::Present(Box::new(newer_same))),
            Some(HoldReason::Refused),
        ),
        (
            Ok(ReconciliationSandbox::Present(Box::new(newer_changed))),
            Some(HoldReason::Raced),
        ),
        (
            Ok(ReconciliationSandbox::Quarantined),
            Some(HoldReason::Raced),
        ),
        (
            Err(SandboxStoreError::Corrupt("durable record".into())),
            None,
        ),
    ] {
        let adapter = LossRecorder {
            seen: Mutex::new(Vec::new()),
            current: true,
            inspection_delay: Duration::ZERO,
            fallback_delay: Duration::ZERO,
            foreign_image: false,
            status: None,
            refuse_home: true,
            headroom: None,
        };
        let port = BindingRecorder {
            adapter: &adapter,
            sandbox: &sandbox,
            lease: &lease,
            publication: Mutex::new(None),
            durable: Mutex::new(Some(durable)),
            discovery: Mutex::new(None),
            placement_revision: scope.placement_revision,
        };
        let holds = BindingHolds::default();
        holds.enable_diagnostics();
        let mut hold = None;
        let actual = recover_binding_attempt(
            &adapter, &holds, "fixture", &scope, &port, &sandbox, &mut hold,
        )
        .await;
        if let Some(reason) = reason {
            assert_eq!(actual.unwrap(), BindingStep::Settled);
            assert_eq!(holds.sample().holds[0].reason, reason);
        } else {
            assert!(
                matches!(actual, Err(SandboxStoreError::Corrupt(detail)) if detail == "durable record")
            );
        }
        assert_eq!(
            *adapter.seen.lock().unwrap(),
            [
                LossCall::BindingLease,
                LossCall::Inspect(
                    RuntimeHandle::new(&binding.runtime_id),
                    binding.provision_generation.unwrap(),
                    sandbox.id.to_string(),
                    Some(binding.runtime_version.clone())
                ),
                LossCall::BindingRead(sandbox.id.clone()),
            ]
        );
    }
}

#[tokio::test]
async fn startup_refresh_requires_progress_after_publication_conflicts() {
    use cma_sandbox_ops::sandbox::{
        reconciliation_loss_observation::same_startup_binding,
        reconciliation_startup_binding_rules::{
            startup_refresh_action, RefreshAction, STARTUP_BINDING_ATTEMPTS,
        },
    };

    let (original, _) = super::runtime_authority_fixture();
    let mut newer = original.clone();
    newer.revision += 1;
    let mut foreign = newer.clone();
    foreign.runtime.as_mut().unwrap().runtime_id = "replacement".into();
    assert_eq!(STARTUP_BINDING_ATTEMPTS, 3);
    for (published, candidate, attempt, expected) in [
        (true, &original, 2, RefreshAction::Raced),
        (false, &original, 2, RefreshAction::Retry),
        (true, &newer, 2, RefreshAction::Retry),
        (true, &newer, 3, RefreshAction::RevisionChurn),
        (true, &foreign, 2, RefreshAction::Raced),
        (false, &original, 3, RefreshAction::Raced),
    ] {
        assert_eq!(
            startup_refresh_action(
                published,
                same_startup_binding(&original, candidate),
                original.revision,
                candidate.revision,
                attempt,
            ),
            expected,
        );
    }

    use cma_sandbox_domain::lease::MajorOpKind;

    let (mut original, status) = super::runtime_authority_fixture();
    let lease = ActiveOpLease::successor(
        None,
        "binding-op".into(),
        MajorOpKind::ReviveSandbox,
        "member".into(),
        1,
    )
    .unwrap();
    original.hydrate_operation_lease(Some(lease.clone()));
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        buckets: &[layer2_core::sandbox_shard_id(original.id.as_str())],
        placement_revision: 8,
    };
    let mut wrong_id = original.clone();
    wrong_id.id = SandboxId("unrelated-sandbox".into());
    for (refreshed, matches) in [(original.clone(), true), (wrong_id, false)] {
        let adapter = LossRecorder {
            seen: Mutex::new(Vec::new()),
            current: true,
            inspection_delay: Duration::ZERO,
            fallback_delay: Duration::ZERO,
            foreign_image: false,
            status: Some(status.clone()),
            refuse_home: false,
            headroom: None,
        };
        let port = BindingRecorder {
            adapter: &adapter,
            sandbox: &original,
            lease: &lease,
            publication: Mutex::new(Some(Publication::StaleFence)),
            durable: Mutex::new(Some(Ok(ReconciliationSandbox::Present(Box::new(
                refreshed,
            ))))),
            discovery: Mutex::new(None),
            placement_revision: scope.placement_revision,
        };
        let holds = BindingHolds::default();
        let recovery = BindingRecovery {
            adapter: &adapter,
            holds: &holds,
            deployment_id: "fixture",
            port: &port,
        };
        let result = recovery.recover_candidate(&scope, &original).await;
        if matches {
            assert!(result.unwrap());
        } else {
            assert!(matches!(result, Err(SandboxStoreError::Corrupt(_))));
        }
        let binding = original.runtime.as_ref().unwrap();
        assert_eq!(
            *adapter.seen.lock().unwrap(),
            [
                LossCall::BindingLease,
                LossCall::Inspect(
                    RuntimeHandle::new(&binding.runtime_id),
                    status.generation,
                    original.id.to_string(),
                    Some(binding.runtime_version.clone())
                ),
                LossCall::BindingPublish,
                LossCall::BindingRead(original.id.clone()),
            ]
        );
    }
}

struct CheckpointRecorder<'a> {
    calls: &'a Mutex<Vec<LossCall>>,
    position: Mutex<Option<CheckpointPosition>>,
}

#[async_trait::async_trait]
impl StartupCheckpointPort for CheckpointRecorder<'_> {
    async fn load(&self, scope: &WorkScope<'_>) -> Result<CheckpointPosition, SandboxStoreError> {
        self.calls
            .lock()
            .unwrap()
            .push(LossCall::CheckpointRead(scope.placement_revision));
        Ok(self
            .position
            .lock()
            .unwrap()
            .take()
            .expect("one checkpoint load"))
    }

    async fn advance(
        &self,
        scope: &WorkScope<'_>,
        previous: Option<&ScopedCursor<String>>,
        next: Option<&ScopedCursor<String>>,
    ) -> Result<(), SandboxStoreError> {
        self.calls.lock().unwrap().push(LossCall::CheckpointWrite(
            scope.placement_revision,
            previous.map(|value| value.after.clone()),
            next.map(|value| value.after.clone()),
        ));
        Ok(())
    }
}

#[tokio::test]
async fn startup_checkpoint_records_only_settled_pages_while_current() {
    use cma_sandbox_domain::lease::MajorOpKind;

    let (sandbox, _) = super::runtime_authority_fixture();
    let lease = ActiveOpLease::successor(
        None,
        "binding-op".into(),
        MajorOpKind::ReviveSandbox,
        "member".into(),
        1,
    )
    .unwrap();
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        buckets: &[],
        placement_revision: 8,
    };
    let cursor = |revision| ScopedCursor {
        placement_revision: revision,
        after: "previous".into(),
    };
    for (current, position, continuation, expected) in [
        (false, CheckpointPosition::Beginning, None, vec![]),
        (
            true,
            CheckpointPosition::Complete,
            None,
            vec![LossCall::CheckpointRead(8)],
        ),
        (
            true,
            CheckpointPosition::After(cursor(7)),
            None,
            vec![LossCall::CheckpointRead(8)],
        ),
        (
            true,
            CheckpointPosition::After(cursor(8)),
            None,
            vec![
                LossCall::CheckpointRead(8),
                LossCall::Discover(8, 32, Some("previous".into())),
                LossCall::Headroom(vec![]),
                LossCall::CheckpointWrite(8, Some("previous".into()), None),
            ],
        ),
        (
            true,
            CheckpointPosition::Beginning,
            Some("invalid-empty-page-cursor".into()),
            vec![LossCall::CheckpointRead(8), LossCall::Discover(8, 32, None)],
        ),
    ] {
        let invalid_page = continuation.is_some();
        let authority_lost = !current
            || matches!(&position,
            CheckpointPosition::After(cursor) if cursor.placement_revision != scope.placement_revision);
        let adapter = LossRecorder {
            seen: Mutex::new(Vec::new()),
            current,
            inspection_delay: Duration::ZERO,
            fallback_delay: Duration::ZERO,
            foreign_image: false,
            status: None,
            refuse_home: false,
            headroom: None,
        };
        let port = BindingRecorder {
            adapter: &adapter,
            sandbox: &sandbox,
            lease: &lease,
            publication: Mutex::new(None),
            durable: Mutex::new(None),
            discovery: Mutex::new(Some(StoredPage {
                items: vec![],
                next: continuation,
            })),
            placement_revision: scope.placement_revision,
        };
        let checkpoints = CheckpointRecorder {
            calls: &adapter.seen,
            position: Mutex::new(Some(position)),
        };
        let holds = BindingHolds::default();
        let recovery = BindingRecovery {
            adapter: &adapter,
            holds: &holds,
            deployment_id: "fixture",
            port: &port,
        };
        let result = recovery.advance_checkpoint(&scope, &checkpoints).await;
        if invalid_page {
            assert!(matches!(result, Err(SandboxStoreError::Corrupt(_))));
        } else if authority_lost {
            assert!(matches!(result, Ok(Page::AuthorityLost)));
        } else {
            assert!(matches!(result, Ok(Page::Settled { next: None })));
        }
        assert_eq!(*adapter.seen.lock().unwrap(), expected);
    }
}

#[test]
fn startup_publication_preserves_readiness_and_the_original_boot() {
    let (sandbox, status) = super::runtime_authority_fixture();
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let record = |sandbox: &Sandbox, status: &RuntimeStatus| {
        apply_startup_status(ObservedBinding {
            sandbox,
            lease: None,
            generation: status.generation,
            status,
            observed_at: now,
        })
        .unwrap()
    };
    assert_eq!(
        record(&sandbox, &status),
        (Publication::AlreadyObserved, sandbox.clone())
    );

    let mut unready = status.clone();
    unready.credential_ready = false;
    assert_eq!(
        record(&sandbox, &unready),
        (Publication::Superseded, sandbox.clone())
    );
    unready.installation_ready = false;
    unready.credential_ready = true;
    assert_eq!(
        record(&sandbox, &unready),
        (Publication::Superseded, sandbox.clone())
    );

    let mut replacement = status.clone();
    replacement.boot_id = "b".repeat(32);
    assert_eq!(
        record(&sandbox, &replacement),
        (Publication::Superseded, sandbox.clone())
    );

    let mut unobserved = sandbox.clone();
    unobserved.runtime.as_mut().unwrap().boot_id = None;
    let (publication, written) = record(&unobserved, &status);
    assert_eq!(publication, Publication::Published);
    assert_eq!(written.revision, unobserved.revision + 1);
    assert_eq!(written.updated_at, layer2_core::rfc3339_at(now));
    assert_eq!(written.runtime.unwrap().boot_id, Some(status.boot_id));
}

#[test]
fn binding_page_updates_keep_exact_cursor_and_retry_limit() {
    use cma_sandbox_ops::{
        rules::Phase,
        sandbox::reconciliation_loss_rules::{binding_page_action, BindingPageAction},
    };
    let exact = ScopedCursor {
        placement_revision: 9,
        after: "original".to_owned(),
    };
    assert_eq!(
        binding_page_action(
            StartupPage::Settled {
                next: Some(&exact)
            },
            2,
            Some(7)
        ),
        BindingPageAction::Settled {
            next: Some(&exact),
            phase: None
        },
    );
    for (fence, phase) in [
        (Some(0), Phase::OrphanInventory),
        (None, Phase::PlatformSpend),
    ] {
        assert_eq!(
            binding_page_action::<u64>(StartupPage::Settled { next: None }, 2, fence),
            BindingPageAction::Settled {
                next: None,
                phase: Some(phase)
            },
        );
    }
    assert_eq!(
        binding_page_action::<u64>(StartupPage::Retry, 1, Some(7)),
        BindingPageAction::Retry { attempts: 2 }
    );
    for (previous, expected) in [(2, 3), (u8::MAX, u8::MAX)] {
        assert_eq!(
            binding_page_action::<u64>(StartupPage::Retry, previous, Some(7)),
            BindingPageAction::Exhausted {
                attempts: expected,
                phase: Phase::PlatformSpend
            },
        );
    }
    assert_eq!(
        binding_page_action::<u64>(StartupPage::AuthorityLost, 2, Some(7)),
        BindingPageAction::AuthorityLost
    );
}

#[test]
fn reconciliation_keeps_exact_placement_and_orphan_authority() {
    use cma_sandbox_ops::sandbox::reconciliation_loss_rules::{
        reconciliation_orphan_fence, reconciliation_orphan_member,
        reconciliation_placement_matches, reconciliation_rank_zero, reconciliation_unscoped_orphan,
    };

    let buckets = [2, 9];
    assert!(reconciliation_placement_matches(7, Some((7, &buckets)), 9));
    assert!(!reconciliation_placement_matches(7, Some((8, &buckets)), 9));
    assert!(!reconciliation_placement_matches(7, Some((7, &buckets)), 3));
    assert!(!reconciliation_placement_matches(7, None, 9));
    assert_eq!(
        reconciliation_rank_zero(7, Some(("leader", 7, true))),
        Some("leader")
    );
    assert_eq!(
        reconciliation_rank_zero(7, Some(("follower", 7, false))),
        None
    );
    assert_eq!(reconciliation_rank_zero(7, Some(("stale", 8, true))), None);
    assert_eq!(reconciliation_rank_zero::<&str>(7, None), None);
    assert!(reconciliation_orphan_fence(7, 21, 7, Some(21)));
    assert!(!reconciliation_orphan_fence(7, 21, 8, Some(21)));
    assert!(!reconciliation_orphan_fence(7, 21, 7, Some(22)));
    assert!(!reconciliation_orphan_fence(7, 21, 7, None));
    assert!(reconciliation_orphan_member("owner", Some("owner")));
    assert!(!reconciliation_orphan_member("owner", Some("successor")));
    assert!(!reconciliation_orphan_member("owner", None));
    assert!(reconciliation_unscoped_orphan(true, 0));
    assert!(!reconciliation_unscoped_orphan(false, 0));
    assert!(!reconciliation_unscoped_orphan(true, 1));
}

#[tokio::test]
async fn orphan_confirmation_rereads_leader_only_after_success() {
    use cma_sandbox_ops::sandbox::reconciliation_loss_observation::confirm_orphan_leader;
    use std::cell::RefCell;

    for (confirmation, leader, expected, order) in [
        (
            Err("store"),
            Some("original"),
            Err("store"),
            &["confirm"][..],
        ),
        (
            Ok(false),
            Some("original"),
            Err("conflict"),
            &["confirm"][..],
        ),
        (Ok(true), None, Err("conflict"), &["confirm", "leader"][..]),
        (
            Ok(true),
            Some("original"),
            Ok(()),
            &["confirm", "leader"][..],
        ),
    ] {
        let effects = RefCell::new(Vec::new());
        let result = confirm_orphan_leader(
            async {
                effects.borrow_mut().push("confirm");
                confirmation
            },
            || {
                effects.borrow_mut().push("leader");
                leader
            },
            || "conflict",
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(effects.into_inner(), order);
    }
}

#[test]
fn reconciliation_entry_requires_current_placement() {
    use cma_sandbox_ops::sandbox::reconciliation_loss_rules::{
        reconciliation_entry,
        ReconciliationEntry::{Refused, Reset, Reuse},
    };

    for (test_fixture, router, revision, previous, action) in [
        (false, false, None, None, Refused),
        (true, true, None, Some(None), Refused),
        (true, false, None, Some(None), Reuse),
        (true, false, None, Some(Some(7)), Reset),
        (false, true, Some(7), Some(None), Reset),
        (false, true, Some(7), Some(Some(7)), Reuse),
        (false, true, Some(7), Some(Some(8)), Reset),
        (false, true, Some(7), None, Reuse),
    ] {
        assert_eq!(
            reconciliation_entry(test_fixture, router, revision, previous),
            action
        );
    }
}

#[test]
fn only_scoped_authority_drains_without_a_step_deadline() {
    use cma_sandbox_ops::{
        rules::Phase, sandbox::reconciliation_loss_rules::reconciliation_step_deadline,
    };

    for phase in [
        Phase::Inventory,
        Phase::Authority,
        Phase::OrphanInventory,
        Phase::OrphanAuthority,
        Phase::Runtimes,
        Phase::HomeInventory,
        Phase::PlatformSpend,
        Phase::Policy,
        Phase::Candidates,
        Phase::Profiles,
        Phase::ManualUpdate,
        Phase::IdlePause,
        Phase::Complete,
    ] {
        assert!(reconciliation_step_deadline(false, phase), "{phase:?}");
        assert_eq!(
            reconciliation_step_deadline(true, phase),
            phase != Phase::Authority
        );
    }
}

#[test]
fn orphan_inventory_route_and_reset_stay_in_orphan_phases() {
    use cma_sandbox_ops::{
        rules::Phase,
        sandbox::reconciliation_loss_rules::{
            orphan_inventory_reset, orphan_scan_entry,
            OrphanScanEntry::{ConfirmClaim, RunPhase, Withdraw},
        },
    };

    for (phase, orphan) in [
        (Phase::Inventory, false),
        (Phase::Authority, false),
        (Phase::OrphanInventory, true),
        (Phase::OrphanAuthority, true),
        (Phase::Runtimes, true),
        (Phase::HomeInventory, true),
        (Phase::PlatformSpend, false),
        (Phase::Policy, false),
        (Phase::Candidates, false),
        (Phase::Profiles, false),
        (Phase::ManualUpdate, false),
        (Phase::IdlePause, false),
        (Phase::Complete, false),
    ] {
        assert_eq!(
            orphan_inventory_reset(phase, true),
            orphan.then_some(Phase::OrphanInventory)
        );
        assert_eq!(
            orphan_inventory_reset(phase, false),
            orphan.then_some(Phase::PlatformSpend)
        );
        assert_eq!(orphan_scan_entry(phase, false, false, None), RunPhase);
        assert_eq!(
            orphan_scan_entry(phase, false, true, None),
            if orphan { Withdraw } else { RunPhase }
        );
        assert_eq!(
            orphan_scan_entry(phase, true, true, Some(7)),
            if orphan { Withdraw } else { RunPhase }
        );
        assert_eq!(
            orphan_scan_entry(phase, false, true, Some(7)),
            if orphan { ConfirmClaim } else { RunPhase }
        );
    }
}

#[test]
fn orphan_home_lease_keeps_original_custody() {
    use cma_sandbox_ops::sandbox::reconciliation_loss_rules::{orphan_home_lease, OrphanHomeLease};

    assert_eq!(
        orphan_home_lease(Some(("current-member", 17)), Some(33)),
        Ok(OrphanHomeLease {
            member: "current-member",
            revision: 17,
            fence: 33,
        })
    );
    assert_eq!(
        orphan_home_lease(Some(("current-member", 17)), None),
        Err(())
    );
    for fence in [None, Some(33)] {
        assert_eq!(
            orphan_home_lease(None, fence),
            Ok(OrphanHomeLease {
                member: "fixture-member",
                revision: 0,
                fence: 0,
            })
        );
    }
}

#[test]
fn orphan_custody_only_advances_after_the_final_page() {
    use cma_sandbox_ops::{
        rules::Phase, sandbox::reconciliation_loss_rules::orphan_custody_page_end,
    };

    assert_eq!(orphan_custody_page_end(&Some("opaque-cursor")), None);
    assert_eq!(orphan_custody_page_end(&Some("")), None);
    assert_eq!(
        orphan_custody_page_end(&None::<&str>),
        Some(Phase::Runtimes)
    );
}

#[tokio::test]
async fn custody_read_checks_the_live_claim_only_for_a_readable_page() {
    use cma_sandbox_ops::sandbox::reconciliation_loss_observation::read_orphan_custody_page;
    use std::cell::RefCell;

    let effects = RefCell::new(Vec::new());
    let confirm_error = SandboxStoreError::Corrupt("claim read".to_owned());
    let errors = super::retained_control::sandbox_store_errors_except_conflict()
        .into_iter()
        .chain([SandboxStoreError::Conflict]);
    for error in errors {
        let expected = match &error {
            SandboxStoreError::Corrupt(_) => Ok(None),
            _ => Err(error.clone()),
        };
        let result = read_orphan_custody_page(
            async {
                effects.borrow_mut().push("page");
                Err::<u64, _>(error)
            },
            async { panic!("an unreadable page must not poll confirmation") },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(effects.take(), ["page"]);
    }
    for (confirmation, expected) in [
        (Ok(()), Ok(Some(41))),
        (
            Err(SandboxStoreError::Conflict),
            Err(SandboxStoreError::Conflict),
        ),
        (Err(confirm_error.clone()), Err(confirm_error)),
    ] {
        let result = read_orphan_custody_page(
            async {
                effects.borrow_mut().push("page");
                Ok(41)
            },
            async {
                effects.borrow_mut().push("claim");
                confirmation
            },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(effects.take(), ["page", "claim"]);
    }
}

#[test]
fn binding_refresh_precedes_retained_tail_and_completion() {
    use cma_sandbox_ops::{
        rules::Phase,
        sandbox::reconciliation_loss_rules::{
            reconciliation_binding_phase, reconciliation_queue_refresh,
            reconciliation_refresh_finish, ReconciliationRefreshFinish,
        },
    };

    for (phase, binding) in [
        (Phase::Inventory, true),
        (Phase::Authority, true),
        (Phase::OrphanInventory, false),
        (Phase::OrphanAuthority, false),
        (Phase::Runtimes, false),
        (Phase::HomeInventory, false),
        (Phase::PlatformSpend, false),
        (Phase::Policy, false),
        (Phase::Candidates, false),
        (Phase::Profiles, false),
        (Phase::ManualUpdate, false),
        (Phase::IdlePause, false),
        (Phase::Complete, false),
    ] {
        assert_eq!(reconciliation_binding_phase(phase), binding);
        assert_eq!(reconciliation_queue_refresh(false, phase), !binding);
        assert!(!reconciliation_queue_refresh(true, phase));
        assert_eq!(
            reconciliation_refresh_finish(Some(phase), Phase::Complete),
            ReconciliationRefreshFinish {
                clear_refresh: !binding,
                complete: !binding
            }
        );
        assert_eq!(
            reconciliation_refresh_finish(Some(phase), Phase::Runtimes),
            ReconciliationRefreshFinish {
                clear_refresh: !binding,
                complete: false
            }
        );
    }
    assert_eq!(
        reconciliation_refresh_finish(None, Phase::Complete),
        ReconciliationRefreshFinish {
            clear_refresh: false,
            complete: true
        }
    );
}

#[test]
fn orphan_fence_changes_keep_the_exact_new_token() {
    use cma_sandbox_ops::sandbox::reconciliation_loss_rules::{
        orphan_fence_change,
        OrphanFenceChange::{Acquired, Lost, Unchanged},
    };
    for (stored, observed, expected) in [
        (None, None, Unchanged),
        (Some(7), Some(7), Unchanged),
        (Some(7), None, Lost),
        (Some(7), Some(8), Acquired(8)),
        (None, Some(17), Acquired(17)),
    ] {
        assert_eq!(orphan_fence_change(stored, observed), expected);
    }
}

#[tokio::test]
async fn orphan_renewal_checks_leader_only_after_a_fence() {
    use cma_sandbox_ops::sandbox::reconciliation_loss_observation::renew_orphan_fence;
    use std::cell::RefCell;

    let effects = RefCell::new(Vec::new());
    for (claim, current, expected, order) in [
        (
            Err("store unavailable"),
            Some(1),
            Err("store unavailable"),
            vec!["claim"],
        ),
        (Ok(None), Some(1), Ok(None), vec!["claim"]),
        (Ok(Some(17)), None, Ok(None), vec!["claim", "leader"]),
        (Ok(Some(29)), Some(3), Ok(Some(29)), vec!["claim", "leader"]),
    ] {
        let result = renew_orphan_fence(
            async {
                effects.borrow_mut().push("claim");
                claim
            },
            || {
                effects.borrow_mut().push("leader");
                current
            },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(effects.take(), order);
    }
}
