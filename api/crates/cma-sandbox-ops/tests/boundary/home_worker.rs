use cma_sandbox_ops::worker::home::retain_home_observation;

#[test]
fn home_observation_rule() {
    let (mut before, _) = super::runtime_authority_fixture();
    let mut observed = before.clone();
    observed.revision += 1;
    let allocated = observed.lifecycle.home.clone();
    before.lifecycle.home.as_mut().unwrap().receipt = None;

    assert!(retain_home_observation(
        observed.clone(),
        before.lifecycle.home.clone(),
        before.clone()
    )
    .is_none());
    let mut concurrent = before.clone();
    concurrent.revision = 9;
    concurrent.last_activity_at = "2026-09-05T00:00:05Z".into();
    concurrent
        .updated_at
        .clone_from(&concurrent.last_activity_at);
    let mut expected = concurrent.clone();
    expected.lifecycle.home = allocated;
    assert_eq!(
        retain_home_observation(
            observed.clone(),
            before.lifecycle.home.clone(),
            concurrent.clone()
        ),
        Some(expected)
    );
    let mut older_activity = concurrent.clone();
    older_activity.last_activity_at = "2026-09-04T00:00:00Z".into();
    assert!(retain_home_observation(
        observed.clone(),
        before.lifecycle.home.clone(),
        older_activity
    )
    .is_none());
    concurrent.owner = layer2_core::SubjectId("other-owner".into());
    assert!(retain_home_observation(observed, before.lifecycle.home.clone(), concurrent).is_none());
}

#[tokio::test]
async fn cold_home_journal_previews_only_unassigned_homes() {
    use std::cell::Cell;

    use cma_sandbox_ops::worker::home::select_cold_home_journal;

    let previews = Cell::new(0);
    for (journal, home, capability, expected, expected_previews) in [
        (true, false, Ok(("unused", false)), Ok((true, None)), 0),
        (true, true, Err("must skip preview"), Ok((true, None)), 0),
        (false, true, Err("must skip preview"), Ok((false, None)), 0),
        (
            false,
            false,
            Ok(("first preview", true)),
            Ok((true, Some("first preview"))),
            1,
        ),
        (
            false,
            false,
            Ok(("second preview", false)),
            Ok((false, Some("second preview"))),
            2,
        ),
        (
            false,
            false,
            Err("preview unavailable"),
            Err("preview unavailable"),
            3,
        ),
    ] {
        let observed = select_cold_home_journal(journal, home, async {
            previews.set(previews.get() + 1);
            capability
        })
        .await;
        assert_eq!(observed, expected);
        assert_eq!(previews.get(), expected_previews);
    }
}

#[tokio::test]
async fn cold_home_confirm_observes_only_the_selected_writes() {
    use std::cell::RefCell;

    use cma_sandbox_ops::worker::home::{
        cold_home_publish_result, confirm_cold_home_dispatch, ColdHomeWrite,
        ColdHomeWriteRefusal::{CustodyLost, Retry},
    };
    use ColdHomeWrite::{Applied, StaleFence, StoreError, Superseded};

    for (write, expected) in [
        (Applied, Ok(())),
        (StaleFence, Err(CustodyLost)),
        (Superseded, Err(Retry)),
        (StoreError, Err(Retry)),
    ] {
        assert_eq!(cold_home_publish_result(write), expected);
    }
    for (use_journal, begin, plain, expected, order) in [
        (false, StoreError, Applied, Ok(false), &["plain"][..]),
        (
            false,
            StoreError,
            StaleFence,
            Err(CustodyLost),
            &["plain"][..],
        ),
        (true, Applied, StoreError, Ok(true), &["journal"][..]),
        (
            true,
            StaleFence,
            Applied,
            Ok(false),
            &["journal", "plain"][..],
        ),
        (
            true,
            Superseded,
            StoreError,
            Err(Retry),
            &["journal", "plain"][..],
        ),
        (true, StoreError, Applied, Err(Retry), &["journal"][..]),
    ] {
        let reads = RefCell::new(Vec::new());
        let actual = confirm_cold_home_dispatch(
            use_journal,
            async {
                reads.borrow_mut().push("journal");
                begin
            },
            async {
                reads.borrow_mut().push("plain");
                plain
            },
        )
        .await;
        assert_eq!(actual, expected);
        assert_eq!(reads.into_inner(), order);
    }
}

#[test]
fn cold_home_entry_requires_no_runtime() {
    use cma_sandbox_ops::worker::home::cold_home_entry;

    assert!(cold_home_entry(None::<&u64>));
    assert!(!cold_home_entry(Some(&71u64)));
}

#[tokio::test]
async fn cold_home_progress_uses_only_the_supplied_release() {
    use std::cell::RefCell;

    use cma_sandbox_ops::worker::home::{
        write_cold_home_progress, ColdHomeWrite, ColdHomeWriteRefusal,
    };
    use ColdHomeWrite::{Applied, StaleFence};

    let observed_release = String::from("observed release");
    for (release, expected, effect) in [
        (None, Ok(()), "plain"),
        (
            Some(&observed_release),
            Err(ColdHomeWriteRefusal::CustodyLost),
            "release-bound",
        ),
    ] {
        let effects = RefCell::new(Vec::new());
        let result = write_cold_home_progress(
            release,
            async {
                effects.borrow_mut().push("plain");
                Applied
            },
            |received| {
                assert!(std::ptr::eq(received, &observed_release));
                async {
                    effects.borrow_mut().push("release-bound");
                    StaleFence
                }
            },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(effects.into_inner(), [effect]);
    }
}

#[test]
fn cold_home_recheck_uses_the_first_deadline() {
    use cma_sandbox_ops::worker::home::cold_home_recheck_budget;

    for (lease, deadline, now, expected) in [
        (7, 9, 5, Some(2)),
        (9, 6, 5, Some(1)),
        (9, 5, 5, Some(0)),
        (4, 9, 5, None),
        (9, 4, 5, None),
        (i64::MAX, i64::MAX, i64::MIN, Some(i64::MAX as u64)),
        (i64::MIN, i64::MAX, i64::MAX, None),
    ] {
        assert_eq!(cold_home_recheck_budget(lease, deadline, now), expected);
    }
}

#[tokio::test]
async fn cold_home_dispatch_keeps_original_receipt_and_effect() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    };

    use cma_sandbox_ops::worker::{
        cold_home_dispatch::complete_original_home_dispatch, home::ColdHomeStoreDispatch,
    };
    use layer3_adapter::{
        AdapterError, HomePreparation, HomeProvisionReceipt, HomeVolumeAttachment,
        HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeScope, HomeVolumeStore, Result,
    };

    struct Storage {
        verified: Mutex<Vec<HomeVolumeAttachment>>,
        refuse: bool,
    }
    #[async_trait::async_trait]
    impl HomeVolumeStore for Storage {
        async fn inventory(&self) -> Result<Vec<HomeVolumeAttachment>> {
            panic!("Home dispatch must use its original request");
        }

        async fn prepare(&self, _: &HomeVolumeRequest) -> Result<HomeVolumeReceipt> {
            panic!("only the supplied original preparation may be polled");
        }

        async fn verify(&self, home: &HomeVolumeAttachment) -> Result<()> {
            self.verified.lock().unwrap().push(home.clone());
            if self.refuse {
                return Err(AdapterError::Unavailable(
                    "original verification failed".into(),
                ));
            }
            Ok(())
        }

        async fn remove(&self, _: &HomeVolumeRequest, _: Option<&HomeVolumeReceipt>) -> Result<()> {
            panic!("Home dispatch does not release storage");
        }
    }

    let home = super::home_retirement::attachment();
    let scope = HomeVolumeScope::from_authority("fixture", &["owner-test"]).unwrap();
    let ack: HomeProvisionReceipt = serde_json::from_value(serde_json::json!({
        "provider_scope": scope,
        "home": home,
        "operation_id": "fixture-create",
        "creation_resource_version": "2",
        "creation_response_sha256": "a".repeat(64),
    }))
    .unwrap();
    let original = ack.home().receipt.clone();
    let storage = Storage {
        verified: Mutex::default(),
        refuse: false,
    };

    let posts = AtomicUsize::new(0);
    let post = || async {
        posts.fetch_add(1, Ordering::Relaxed);
        Ok((original.clone(), Some(ack.clone())))
    };
    let finished = complete_original_home_dispatch(
        &storage,
        ColdHomeStoreDispatch::First,
        HomePreparation::Create(Box::pin(post())),
    )
    .await
    .unwrap();
    assert_eq!(finished, (original.clone(), Some(ack.clone())));
    let observed = complete_original_home_dispatch(
        &storage,
        ColdHomeStoreDispatch::Observe,
        HomePreparation::Existing(original.clone()),
    )
    .await
    .unwrap();
    assert_eq!(observed, (original.clone(), None));
    let unresolved = complete_original_home_dispatch(
        &storage,
        ColdHomeStoreDispatch::Observe,
        HomePreparation::Create(Box::pin(post())),
    )
    .await;
    assert!(matches!(unresolved, Err(AdapterError::Unavailable(_))));
    let equal = complete_original_home_dispatch(
        &storage,
        ColdHomeStoreDispatch::Accepted(Box::new(ack.clone())),
        HomePreparation::Existing(original.clone()),
    )
    .await
    .unwrap();
    assert_eq!(equal, (original.clone(), Some(ack.clone())));
    assert!(storage.verified.lock().unwrap().is_empty());

    let mut changed = original.clone();
    changed
        .native_authority
        .as_mut()
        .unwrap()
        .claim
        .resource_version = "07".into();
    let different = complete_original_home_dispatch(
        &storage,
        ColdHomeStoreDispatch::Accepted(Box::new(ack.clone())),
        HomePreparation::Existing(changed),
    )
    .await
    .unwrap();
    assert_eq!(different, (original.clone(), Some(ack.clone())));
    let no_observation = complete_original_home_dispatch(
        &storage,
        ColdHomeStoreDispatch::Accepted(Box::new(ack.clone())),
        HomePreparation::Create(Box::pin(post())),
    )
    .await
    .unwrap();
    assert_eq!(no_observation, (original.clone(), Some(ack.clone())));
    assert_eq!(posts.load(Ordering::Relaxed), 1);
    assert_eq!(
        *storage.verified.lock().unwrap(),
        [home.clone(), home.clone()]
    );

    let failing = Storage {
        verified: Mutex::default(),
        refuse: true,
    };
    let mut missing_native = original;
    missing_native.native_authority = None;
    let refused = complete_original_home_dispatch(
        &failing,
        ColdHomeStoreDispatch::Accepted(Box::new(ack)),
        HomePreparation::Existing(missing_native),
    )
    .await;
    assert!(
        matches!(refused, Err(AdapterError::Unavailable(message)) if message == "original verification failed")
    );
    assert_eq!(*failing.verified.lock().unwrap(), [home]);
}

#[test]
fn cold_home_revision_keeps_the_later_timestamp() {
    use cma_sandbox_ops::worker::cold_home_dispatch::advance_cold_home_revision;

    for (previous, observed, expected) in [("a", "b", "b"), ("b", "a", "b"), ("b", "b", "b")] {
        let mut revision = 9;
        let mut timestamp = previous.to_owned();
        let returned =
            advance_cold_home_revision(&mut revision, &mut timestamp, || observed.into());
        assert_eq!(returned, Some(9));
        assert_eq!(revision, 10);
        assert_eq!(timestamp, expected);
    }
    let mut exhausted = u64::MAX;
    let mut timestamp = String::from("last");
    assert_eq!(
        advance_cold_home_revision(&mut exhausted, &mut timestamp, || panic!(
            "no clock on exhausted revision"
        )),
        None
    );
    assert_eq!(exhausted, u64::MAX);
    assert_eq!(timestamp, "last");
}
#[test]
fn cold_home_execution_keeps_pinned_policy() {
    use cma_sandbox_ops::worker::home::{cold_home_execution, ColdHomeExecution};

    let old = String::from("pinned");
    for has_home in [false, true] {
        assert_eq!(
            cold_home_execution(Some(&old), has_home, String::from("configured")),
            ColdHomeExecution::Keep
        );
    }
    assert_eq!(
        cold_home_execution(None, false, String::from("configured")),
        ColdHomeExecution::Defer(String::from("configured"))
    );
    assert_eq!(
        cold_home_execution(None, true, String::from("configured")),
        ColdHomeExecution::Persist(String::from("configured"))
    );
}

#[test]
fn cold_home_pool_recovery_keeps_original_fence() {
    use cma_sandbox_ops::worker::home::{cold_home_recover_pool, cold_home_warm_pool};

    let pool = String::from("configured pool");
    assert!(std::ptr::eq(
        cold_home_warm_pool(Some(&pool), false).unwrap(),
        &pool
    ));
    assert!(cold_home_warm_pool(Some(&pool), true).is_none());
    assert!(cold_home_warm_pool::<String>(None, false).is_none());
    assert!(!cold_home_recover_pool(1, 8, 8));
    assert!(!cold_home_recover_pool(1, 7, 8));
    assert!(cold_home_recover_pool(2, 8, 8));
    assert!(cold_home_recover_pool(1, 9, 8));
}

#[test]
fn cold_home_release_keeps_the_original_source_and_value() {
    use cma_sandbox_ops::worker::home::{cold_home_release_guard, ColdHomeReleaseStage};

    let source = String::from("release source");
    let release = String::from("original release");
    for (stage, bypass) in [
        (
            ColdHomeReleaseStage::WarmAdoption {
                has_guarded_pool: false,
            },
            false,
        ),
        (
            ColdHomeReleaseStage::WarmAdoption {
                has_guarded_pool: true,
            },
            true,
        ),
        (
            ColdHomeReleaseStage::ReservedHome { has_canary: false },
            false,
        ),
        (
            ColdHomeReleaseStage::ReservedHome { has_canary: true },
            true,
        ),
    ] {
        for configured in [None, Some(&source)] {
            for original in [None, Some(&release)] {
                for required in [false, true] {
                    let selected = cold_home_release_guard(configured, original, required, stage);
                    assert_eq!(
                        selected.is_some(),
                        required && !bypass && configured.is_some() && original.is_some()
                    );
                    if let Some((observed_source, observed_release)) = selected {
                        assert!(std::ptr::eq(observed_source, &source));
                        assert!(std::ptr::eq(observed_release, &release));
                    }
                }
            }
        }
    }
}

#[test]
fn cold_home_routes_exact_machine_image() {
    use cma_sandbox_ops::worker::home::cold_home_machine_lane;

    assert!(cold_home_machine_lane(Some("machine"), "machine"));
    assert!(!cold_home_machine_lane(Some("machine"), "machine-other"));
    assert!(!cold_home_machine_lane(Some("machine"), "Machine"));
    assert!(!cold_home_machine_lane(None, "machine"));
}

#[test]
fn cold_home_pool_fallback_needs_no_guard_or_claim() {
    use cma_sandbox_ops::worker::home::{
        cold_home_guarded_pool, cold_home_pool_fallback, ColdHomePoolSelection,
        ColdHomeWriteRefusal,
    };

    let guarded = String::from("original pool");
    assert_eq!(
        cold_home_guarded_pool(Some(guarded.clone())),
        ColdHomePoolSelection::Guarded(guarded)
    );
    assert_eq!(
        cold_home_guarded_pool::<String>(None),
        ColdHomePoolSelection::Matching
    );
    assert_eq!(cold_home_pool_fallback(Ok::<_, &str>(false)), Ok(()));
    assert_eq!(
        cold_home_pool_fallback(Ok::<_, &str>(true)),
        Err(ColdHomeWriteRefusal::Retry)
    );
    assert_eq!(
        cold_home_pool_fallback(Err("claim read unavailable")),
        Err(ColdHomeWriteRefusal::Retry)
    );
}

#[test]
fn cold_home_preparation_keeps_original_scope() {
    use cma_sandbox_ops::worker::home::{cold_home_next, ColdHomeNext, ColdHomePreparation};

    let original = String::from("original scope");
    assert_eq!(cold_home_next::<String>(None), ColdHomeNext::Advance);
    for has_pool in [false, true] {
        for has_receipt in [false, true] {
            for released in [false, true] {
                for scope in [None, Some(&original)] {
                    let next = cold_home_next(Some(ColdHomePreparation {
                        has_pool,
                        has_receipt,
                        released,
                        scope,
                    }));
                    if has_pool || has_receipt || released {
                        assert_eq!(next, ColdHomeNext::Advance);
                    } else if let ColdHomeNext::PrepareOriginal(scope) = next {
                        assert!(std::ptr::eq(scope, &original));
                        assert_eq!(*scope, original);
                    } else {
                        assert!(scope.is_none());
                        assert_eq!(next, ColdHomeNext::MissingScope);
                    }
                }
            }
        }
    }
}

#[test]
fn cold_home_recheck_uses_exact_typed_preimage() {
    use cma_sandbox_ops::worker::home::{cold_home_recheck_lease, ColdHomeWriteRefusal};

    let expected = Some(Box::new(("same volume", "current storage generation")));
    let equal = Some(Box::new(("same volume", "current storage generation")));
    let replaced = Some(Box::new(("same volume", "foreign storage generation")));
    let lease = String::from("readback lease");
    let accepted = cold_home_recheck_lease(false, &equal, &expected, Some(&lease), PartialEq::eq);
    assert!(std::ptr::eq(accepted.unwrap(), &lease));
    assert_eq!(
        cold_home_recheck_lease(false, &replaced, &expected, Some(&lease), PartialEq::eq),
        Err(ColdHomeWriteRefusal::Retry)
    );
    assert_eq!(
        cold_home_recheck_lease(false, &replaced, &expected, None::<&String>, PartialEq::eq),
        Err(ColdHomeWriteRefusal::Retry)
    );
    assert_eq!(
        cold_home_recheck_lease(false, &equal, &expected, None::<&String>, PartialEq::eq),
        Err(ColdHomeWriteRefusal::CustodyLost)
    );
    assert_eq!(
        cold_home_recheck_lease(true, &equal, &expected, Some(&lease), |_, _| {
            panic!("a bound runtime must skip the Home comparison");
        }),
        Err(ColdHomeWriteRefusal::Retry)
    );
}

#[tokio::test]
async fn cold_home_runtime_funds_before_confirming_its_dispatch() {
    use std::cell::RefCell;

    use cma_sandbox_ops::worker::home::{
        cold_home_runtime_evidence, prepare_cold_home_runtime, ColdHomeRuntimeRefusal,
        ColdHomeWrite, ColdHomeWriteRefusal,
    };
    use ColdHomeRuntimeRefusal::{Fatal, Publish, Retry};
    use ColdHomeWrite::{Applied, StaleFence, StoreError, Superseded};

    let recorded = String::from("admitted exact image");
    assert_eq!(cold_home_runtime_evidence(Some(&recorded)), Ok(&recorded));
    assert_eq!(cold_home_runtime_evidence(None::<&str>), Err(Fatal));
    for (image, journaled, funding, journal, plain, expected, order) in [
        (
            None,
            true,
            Ok(Some(79)),
            Applied,
            Applied,
            Err(Fatal),
            &[][..],
        ),
        (
            Some(&recorded),
            true,
            Err(true),
            Applied,
            Applied,
            Err(Retry),
            &["funding"][..],
        ),
        (
            Some(&recorded),
            false,
            Err(false),
            Applied,
            Applied,
            Err(Fatal),
            &["funding"][..],
        ),
        (
            Some(&recorded),
            true,
            Ok(Some(79)),
            Applied,
            StoreError,
            Ok((&recorded, Some(79))),
            &["funding", "journal"][..],
        ),
        (
            Some(&recorded),
            false,
            Ok(None),
            StoreError,
            Applied,
            Ok((&recorded, None)),
            &["funding", "plain"][..],
        ),
        (
            Some(&recorded),
            true,
            Ok(Some(79)),
            StaleFence,
            Applied,
            Err(Publish(ColdHomeWriteRefusal::CustodyLost)),
            &["funding", "journal"][..],
        ),
        (
            Some(&recorded),
            false,
            Ok(Some(79)),
            Applied,
            Superseded,
            Err(Publish(ColdHomeWriteRefusal::Retry)),
            &["funding", "plain"][..],
        ),
    ] {
        let observed = RefCell::new(Vec::new());
        let actual = prepare_cold_home_runtime(
            image,
            journaled,
            async {
                observed.borrow_mut().push("funding");
                funding
            },
            async {
                observed.borrow_mut().push("journal");
                journal
            },
            async {
                observed.borrow_mut().push("plain");
                plain
            },
        )
        .await;
        assert_eq!(actual, expected);
        assert_eq!(observed.into_inner(), order);
    }
}

#[test]
fn cold_home_readback_keeps_original_disposition() {
    use cma_sandbox_ops::worker::home::{cold_home_readback, ColdHomeWriteRefusal};

    let parent = String::from("the original Sandbox");
    assert_eq!(
        cold_home_readback(Ok::<_, &str>(Some(parent.clone()))),
        Ok(parent)
    );
    assert_eq!(
        cold_home_readback(Ok::<Option<String>, &str>(None)),
        Err(ColdHomeWriteRefusal::CustodyLost)
    );
    assert_eq!(
        cold_home_readback(Err::<Option<String>, _>("store unavailable")),
        Err(ColdHomeWriteRefusal::Retry)
    );
}

#[tokio::test]
async fn cold_home_readiness_reads_clock_before_qualified_lease() {
    use cma_sandbox_ops::worker::{
        cold_home_dispatch::cold_home_readiness_deadline, home::ColdHomeWriteRefusal,
    };
    use layer2_core::sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind},
        SandboxStoreError,
    };
    use std::{cell::RefCell, time::Duration};
    use tokio::time::Instant;

    let (mut parent, _) = super::runtime_authority_fixture();
    parent.runtime = None;
    parent.hydrate_operation_lease(None);
    let mut current = parent.clone();
    let mut lease = ActiveOpLease::successor(
        None,
        "create:fixture".into(),
        MajorOpKind::ProvisionSandbox,
        "worker".into(),
        0,
    )
    .unwrap();
    lease.lease_until_ms = 20;
    lease.deadline_at_ms = 18;
    current.hydrate_operation_lease(Some(lease));
    let mut foreign_home = current.clone();
    foreign_home.lifecycle.home.as_mut().unwrap().receipt = None;
    let offline = || SandboxStoreError::Unavailable("fixture".into());
    let sample = Instant::now();
    for (clock, readback, expected, order) in [
        (
            Err(offline()),
            Ok(Some(current.clone())),
            Err(ColdHomeWriteRefusal::Retry),
            &["instant", "clock"][..],
        ),
        (
            Ok(18),
            Err(offline()),
            Err(ColdHomeWriteRefusal::Retry),
            &["instant", "clock", "readback"][..],
        ),
        (
            Ok(18),
            Ok(None),
            Err(ColdHomeWriteRefusal::CustodyLost),
            &["instant", "clock", "readback"][..],
        ),
        (
            Ok(18),
            Ok(Some(parent.clone())),
            Err(ColdHomeWriteRefusal::CustodyLost),
            &["instant", "clock", "readback"][..],
        ),
        (
            Ok(18),
            Ok(Some(foreign_home)),
            Err(ColdHomeWriteRefusal::Retry),
            &["instant", "clock", "readback"][..],
        ),
        (
            Ok(16),
            Ok(Some(current.clone())),
            Ok(Some(sample + Duration::from_millis(2))),
            &["instant", "clock", "readback"][..],
        ),
        (
            Ok(18),
            Ok(Some(current.clone())),
            Ok(Some(sample)),
            &["instant", "clock", "readback"][..],
        ),
        (
            Ok(19),
            Ok(Some(current)),
            Ok(None),
            &["instant", "clock", "readback"][..],
        ),
    ] {
        let trace = RefCell::new(Vec::new());
        assert_eq!(
            cold_home_readiness_deadline(
                &parent,
                || {
                    trace.borrow_mut().push("instant");
                    sample
                },
                async {
                    trace.borrow_mut().push("clock");
                    clock
                },
                async {
                    trace.borrow_mut().push("readback");
                    readback
                },
            )
            .await,
            expected
        );
        assert_eq!(trace.into_inner(), order);
    }
}

#[tokio::test]
async fn cold_home_entry_keeps_the_selected_admission_order() {
    use std::{
        collections::VecDeque,
        sync::{Arc, Mutex},
        time::{Duration, SystemTime},
    };

    use cma_core_store::{
        create_rollback::DetachedHomeAuthority, sandbox_storage::V2ExecutingHomeRecovery,
    };
    use cma_operation_runner::fenced_timeout::{
        OperationContext, OperationResource,
        PhaseBError::{CreateCredentialExpiry, CustodyLost, Fatal, RetryAfter},
        QuiescenceTarget,
    };
    use cma_sandbox_ops::worker::{
        cold_home_worker::{
            bind_cold_runtime, ColdHomeAdopted, ColdHomePhaseError, ColdHomePoolRequest,
            ColdHomePort,
        },
        home::{ColdHomePoolSelection, ColdHomeWrite},
    };
    use layer2_core::sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind},
        ProvisioningExecution, Sandbox, SandboxHome, SandboxStoreError,
    };
    use layer3_adapter::{
        create_allocation::{AllocationDispatchJournal, CreateAllocation},
        AdapterError, HomeVolumePolicy, ReleasedRuntime, ReleasedRuntimeSource, RuntimeImage,
        RuntimeProvisionRequest, SandboxAdapter, SandboxSpec,
    };
    use tokio::time::Instant;

    struct ColdHomeEntryAdapter;

    #[async_trait::async_trait]
    impl SandboxAdapter for ColdHomeEntryAdapter {
        fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
            panic!("fixture stops before provider capability discovery");
        }

        async fn provision(
            &self,
            _: &layer3_adapter::SandboxSpec,
        ) -> layer3_adapter::Result<layer3_adapter::RuntimeHandle> {
            panic!("fixture stops before runtime provisioning");
        }

        async fn reconnect_agent(
            &self,
            _: &layer3_adapter::RuntimeHandle,
            _: u64,
            _: &layer3_adapter::AgentOpenRequest,
            _: layer3_adapter::RetainedAgentSettings,
            _: &str,
            _: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
        ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
            panic!("fixture stops before reconnecting an Agent");
        }

        async fn resources(
            &self,
            _: &layer3_adapter::RuntimeHandle,
        ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
            panic!("fixture stops before reading runtime resource usage");
        }

        async fn teardown(&self, _: &layer3_adapter::RuntimeHandle) -> layer3_adapter::Result<()> {
            panic!("fixture stops before teardown");
        }
    }

    struct Port {
        trace: Mutex<Vec<&'static str>>,
        context: OperationContext,
        adapter: ColdHomeEntryAdapter,
        observations: Mutex<VecDeque<SandboxHome>>,
        saved: Mutex<Vec<Option<SandboxHome>>>,
        placed: bool,
        marker: Result<bool, ColdHomePhaseError>,
        journaled: ColdHomeWrite,
        plain: ColdHomeWrite,
        recovery: Option<PoolRecovery>,
        adoptions: Mutex<Vec<ColdHomePoolSelection<String>>>,
    }

    struct PoolRecovery {
        home_policy: HomeVolumePolicy,
        observed: Option<V2ExecutingHomeRecovery>,
    }

    impl ColdHomePort for Port {
        type Pool = ();

        fn context(&self) -> &OperationContext {
            self.trace.lock().unwrap().push("context");
            &self.context
        }

        fn adapter(&self) -> &dyn SandboxAdapter {
            &self.adapter
        }

        fn execution(&self) -> ProvisioningExecution {
            self.trace.lock().unwrap().push("execution");
            ProvisioningExecution::default()
        }

        fn home_policy(&self) -> Option<&HomeVolumePolicy> {
            let recovery = self.recovery.as_ref().expect("Warm Pool policy requested");
            Some(&recovery.home_policy)
        }

        fn warm_pool(&self) -> Option<&Self::Pool> {
            assert!(self.recovery.is_some(), "unexpected Warm Pool read");
            Some(&())
        }

        fn releases(&self) -> Option<&Arc<dyn ReleasedRuntimeSource>> {
            assert!(self.recovery.is_some(), "unexpected release read");
            None
        }

        fn readiness_recheck_enabled(&self) -> bool {
            false
        }

        fn native_retry_enabled(&self) -> bool {
            false
        }

        fn retry_delay(&self) -> Duration {
            panic!("refused admission cannot start a native retry");
        }

        fn check_placement(&self) -> Result<(), ColdHomePhaseError> {
            self.trace.lock().unwrap().push("placement");
            if self.placed {
                Ok(())
            } else {
                Err(ColdHomePhaseError::CustodyLost)
            }
        }

        fn retry(&self) -> ColdHomePhaseError {
            ColdHomePhaseError::RetryAfter(Duration::from_secs(7))
        }

        fn provider_failure(&self, _: AdapterError) -> ColdHomePhaseError {
            panic!("provider must not be called");
        }

        async fn has_journal(&self) -> Result<bool, ColdHomePhaseError> {
            self.trace.lock().unwrap().push("marker");
            match &self.marker {
                Ok(value) => Ok(*value),
                Err(_) => Err(self.retry()),
            }
        }

        fn journal(
            &self,
        ) -> Result<(CreateAllocation, Arc<dyn AllocationDispatchJournal>), ColdHomePhaseError>
        {
            self.trace.lock().unwrap().push("journal handle");
            Err(ColdHomePhaseError::Fatal)
        }

        async fn reservation(
            &self,
            parent: &Sandbox,
        ) -> Result<(RuntimeProvisionRequest, bool), ColdHomePhaseError> {
            self.trace.lock().unwrap().push("preview");
            if self.recovery.is_none() {
                return Err(ColdHomePhaseError::Fatal);
            }
            let spec = SandboxSpec {
                sandbox_id: parent.id.to_string(),
                runtime_image: Some(format!("registry.example/runtime@sha256:{}", "b".repeat(64))),
                ..SandboxSpec::default()
            };
            Ok((RuntimeProvisionRequest::new(self.context.runtime_generation, spec), false))
        }

        async fn provision_request(
            &self,
            _: &Sandbox,
        ) -> Result<RuntimeProvisionRequest, ColdHomePhaseError> {
            self.trace.lock().unwrap().push("request");
            Err(CreateCredentialExpiry)
        }

        async fn begin_journaled(&self) -> ColdHomeWrite {
            self.trace.lock().unwrap().push("journal");
            self.journaled
        }

        async fn begin_plain(&self) -> ColdHomeWrite {
            self.trace.lock().unwrap().push("plain");
            self.plain
        }

        async fn canary_image(
            &self,
            _: &Sandbox,
        ) -> Result<Option<RuntimeImage>, ColdHomePhaseError> {
            assert!(self.recovery.is_some(), "unexpected canary read");
            Ok(None)
        }

        async fn recover_pool(
            &self,
        ) -> Result<Option<V2ExecutingHomeRecovery>, ColdHomePhaseError> {
            self.trace.lock().unwrap().push("recover");
            let recovery = self.recovery.as_ref().expect("Warm Pool recovery requested");
            Ok(recovery.observed.clone())
        }

        async fn adopt_pool(
            &self,
            _: &Self::Pool,
            request: ColdHomePoolRequest<'_>,
        ) -> Result<Option<ColdHomeAdopted>, ColdHomePhaseError> {
            assert!(self.recovery.is_some(), "unexpected pool adoption");
            self.trace.lock().unwrap().push("adopt");
            self.adoptions.lock().unwrap().push(request.selection);
            Err(CustodyLost)
        }

        async fn has_create_claim(&self, _: &Sandbox) -> Result<bool, ()> {
            panic!("refused admission cannot look up a claim");
        }

        async fn reserve(
            &self,
            _: &RuntimeProvisionRequest,
            _: SandboxHome,
        ) -> Result<SandboxHome, ColdHomePhaseError> {
            panic!("refused admission cannot reserve Home");
        }

        async fn prepare_original_home(
            &self,
            _: &mut Sandbox,
            _: Instant,
        ) -> Result<(), ColdHomePhaseError> {
            panic!("refused admission cannot prepare Home");
        }

        async fn advance(
            &self,
            _: &Sandbox,
            _: Option<Instant>,
            _: bool,
        ) -> Result<Option<SandboxHome>, AdapterError> {
            self.trace.lock().unwrap().push("advance");
            Ok(self.observations.lock().unwrap().pop_front())
        }

        async fn store_clock(&self) -> Result<i64, SandboxStoreError> {
            panic!("refused admission cannot sample the Store clock");
        }

        async fn readback(&self) -> Result<Option<Sandbox>, SandboxStoreError> {
            panic!("refused admission cannot read back progress");
        }

        async fn funding(&self, _: &Sandbox, _: SystemTime) -> Result<Option<u64>, bool> {
            panic!("refused admission cannot read funding");
        }

        async fn save_plain(&self, _: u64, parent: &Sandbox) -> ColdHomeWrite {
            self.trace.lock().unwrap().push("save");
            self.saved
                .lock()
                .unwrap()
                .push(parent.lifecycle.home.as_deref().cloned());
            ColdHomeWrite::Applied
        }

        async fn save_release(&self, _: u64, _: &Sandbox, _: &ReleasedRuntime) -> ColdHomeWrite {
            panic!("refused admission cannot publish release-bound progress");
        }
    }

    use ColdHomeWrite::{Applied, StaleFence, StoreError, Superseded};
    let (bound, _) = super::runtime_authority_fixture();
    let mut unbound = bound.clone();
    unbound.runtime = None;
    unbound.work.execution = None;
    let mut no_home = unbound.clone();
    no_home.lifecycle.home = None;
    let context = OperationContext {
        sandbox_id: unbound.id.clone(),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "create:fixture".into(),
            MajorOpKind::ProvisionSandbox,
            "worker".into(),
            0,
        )
        .unwrap(),
        owner_epoch: 1,
        runtime_generation: 1,
        attempt: 1,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "allocation".into(),
            claim: None,
            controller: None,
        },
    };
    let retry = || RetryAfter(Duration::from_secs(7));
    for (parent, placed, marker, journaled, plain, outcome, trace) in [
        (
            bound,
            true,
            Ok(true),
            StoreError,
            StoreError,
            Ok(None),
            &[][..],
        ),
        (
            unbound.clone(),
            false,
            Ok(true),
            Applied,
            Applied,
            Err(CustodyLost),
            &["placement"][..],
        ),
        (
            unbound.clone(),
            true,
            Err(retry()),
            Applied,
            Applied,
            Err(retry()),
            &["placement", "marker"][..],
        ),
        (
            unbound.clone(),
            true,
            Ok(true),
            Applied,
            StoreError,
            Err(Fatal),
            &["placement", "marker", "journal", "journal handle"][..],
        ),
        (
            unbound.clone(),
            true,
            Ok(true),
            StaleFence,
            StoreError,
            Err(retry()),
            &["placement", "marker", "journal", "plain"][..],
        ),
        (
            unbound.clone(),
            true,
            Ok(false),
            StoreError,
            Superseded,
            Err(retry()),
            &["placement", "marker", "plain"][..],
        ),
        (
            unbound,
            true,
            Ok(false),
            StoreError,
            Applied,
            Err(CreateCredentialExpiry),
            &[
                "placement",
                "marker",
                "plain",
                "context",
                "execution",
                "save",
                "placement",
                "advance",
                "request",
            ][..],
        ),
        (
            no_home,
            true,
            Ok(false),
            Applied,
            Applied,
            Err(Fatal),
            &["placement", "marker", "preview"][..],
        ),
    ] {
        let port = Port {
            trace: Mutex::default(),
            context: context.clone(),
            adapter: ColdHomeEntryAdapter,
            observations: Mutex::default(),
            saved: Mutex::default(),
            placed,
            marker,
            journaled,
            plain,
            recovery: None,
            adoptions: Mutex::default(),
        };
        assert_eq!(bind_cold_runtime(&port, parent).await, outcome);
        assert_eq!(port.trace.into_inner().unwrap(), trace);
    }

    let (mut parent, _) = super::runtime_authority_fixture();
    parent.runtime = None;
    parent.work.execution = Some(ProvisioningExecution::default());
    let retained = super::home_retirement::attachment();
    let claim = retained
        .receipt
        .native_authority
        .as_ref()
        .unwrap()
        .claim
        .clone();
    let pending = SandboxHome {
        request: retained.request,
        receipt: None,
        released: false,
        native_pool: Some(Box::new(layer2_core::sandbox::SandboxNativePool {
            request: claim.request.clone(),
            claim: Some(claim),
            cleaned: false,
            cleanup: None,
        })),
    };
    let mut bound = pending.clone();
    bound.receipt = Some(retained.receipt);
    let mut before_assignment = pending.clone();
    before_assignment.native_pool.as_mut().unwrap().claim = None;
    parent.lifecycle.home = Some(Box::new(before_assignment));
    let port = Port {
        trace: Mutex::default(),
        context: context.clone(),
        adapter: ColdHomeEntryAdapter,
        observations: Mutex::new(VecDeque::from([pending.clone(), bound.clone()])),
        saved: Mutex::default(),
        placed: true,
        marker: Ok(false),
        journaled: StoreError,
        plain: Applied,
        recovery: None,
        adoptions: Mutex::default(),
    };
    assert_eq!(
        bind_cold_runtime(&port, parent).await,
        Err(CreateCredentialExpiry)
    );
    assert_eq!(
        port.trace.into_inner().unwrap(),
        [
            "placement",
            "marker",
            "plain",
            "context",
            "execution",
            "placement",
            "advance",
            "save",
            "placement",
            "advance",
            "save",
            "request"
        ]
    );
    assert_eq!(
        port.saved.into_inner().unwrap(),
        [Some(pending), Some(bound)]
    );

    let (mut parent, _) = super::runtime_authority_fixture();
    parent.runtime = None;
    let home = super::home_retirement::attachment();
    parent.id = layer2_core::SandboxId(home.request.sandbox_id.clone());
    parent.lifecycle.home = None;
    let mut context = context;
    context.sandbox_id = parent.id.clone();
    context.attempt = 2;
    let native = home.receipt.native_authority.as_deref().unwrap();
    let detached = DetachedHomeAuthority {
        claim_name: native.claim.name.clone(),
        claim_uid: native.claim.uid.clone(),
        sandbox_name: native.claim.sandbox_name.clone().unwrap(),
        sandbox_uid: native.sandbox_uid.clone(),
        pvc_name: home.receipt.storage_reference.clone(),
        pvc_uid: native.pvc_uid.clone(),
        pool_id: native.claim.request.pool.config_sha256.clone(),
        image: native.claim.request.pool.spec.image.uri.clone(),
        home_attachment: home.clone(),
        home_receipt: home.receipt.clone(),
    };
    let guarded = String::from("guarded-original-pool");
    for (observed, outcome, adoption, published) in [
        (
            Some(V2ExecutingHomeRecovery::Detached(Box::new(detached))),
            Err(CreateCredentialExpiry),
            None,
            Some(SandboxHome {
                request: home.request.clone(),
                receipt: Some(home.receipt.clone()),
                released: false,
                native_pool: None,
            }),
        ),
        (
            Some(V2ExecutingHomeRecovery::GuardedPool(guarded.clone())),
            Err(CustodyLost),
            Some(ColdHomePoolSelection::Guarded(guarded)),
            None,
        ),
        (None, Err(CustodyLost), Some(ColdHomePoolSelection::Matching), None),
    ] {
        let port = Port {
            trace: Mutex::default(),
            context: context.clone(),
            adapter: ColdHomeEntryAdapter,
            observations: Mutex::default(),
            saved: Mutex::default(),
            placed: true,
            marker: Ok(false),
            journaled: StoreError,
            plain: Applied,
            recovery: Some(PoolRecovery {
                home_policy: home.request.policy.clone(),
                observed,
            }),
            adoptions: Mutex::default(),
        };
        assert_eq!(bind_cold_runtime(&port, parent.clone()).await, outcome);
        let effects: Vec<_> = port
            .trace
            .into_inner()
            .unwrap()
            .into_iter()
            .filter(|call| matches!(*call, "recover" | "adopt" | "save" | "request"))
            .collect();
        if published.is_some() {
            assert_eq!(effects, ["recover", "save", "request"]);
        } else {
            assert_eq!(effects, ["recover", "adopt"]);
        }
        assert_eq!(
            port.adoptions.into_inner().unwrap(),
            adoption.into_iter().collect::<Vec<_>>(),
        );
        let expected: Vec<_> = published.into_iter().map(Some).collect();
        assert_eq!(port.saved.into_inner().unwrap(), expected);
    }
}

#[test]
fn cold_home_recovered_pool_and_scope_are_exact() {
    use cma_sandbox_ops::worker::home::{
        cold_home_pool_recovery, cold_home_scope_result, ColdHomePoolReadback,
        ColdHomePoolRecovery, ColdHomeRuntimeRefusal,
    };

    let receipt = String::from("detached original receipt");
    assert_eq!(
        cold_home_pool_recovery(Some(ColdHomePoolReadback::Detached::<_, String>(
            receipt.clone()
        ))),
        ColdHomePoolRecovery::Detached(receipt)
    );
    let pool = String::from("guarded original pool");
    assert_eq!(
        cold_home_pool_recovery(Some(ColdHomePoolReadback::Guarded::<String, _>(
            pool.clone()
        ))),
        ColdHomePoolRecovery::Adopt(Some(pool))
    );
    assert_eq!(
        cold_home_pool_recovery(None::<ColdHomePoolReadback<String, String>>),
        ColdHomePoolRecovery::Adopt(None)
    );
    assert_eq!(cold_home_scope_result(Some(true)), Ok(()));
    assert_eq!(
        cold_home_scope_result(Some(false)),
        Err(ColdHomeRuntimeRefusal::Fatal)
    );
    assert_eq!(
        cold_home_scope_result(None),
        Err(ColdHomeRuntimeRefusal::Fatal)
    );
}

#[test]
fn cold_home_publication_uses_the_original_observation() {
    use cma_sandbox_ops::worker::home::{
        cold_home_adoption, cold_home_advance, cold_home_needs_reservation, cold_home_reservation,
        ColdHomeAdoption, ColdHomeAdvance, ColdHomeReservation,
    };

    let original = String::from("original Home");
    assert!(cold_home_needs_reservation(None::<&String>));
    assert!(!cold_home_needs_reservation(Some(&original)));
    assert_eq!(
        cold_home_reservation(Some((&original, true))),
        ColdHomeReservation::Keep((&original, true))
    );
    assert_eq!(
        cold_home_reservation(None::<&String>),
        ColdHomeReservation::Read
    );
    assert!(matches!(
        cold_home_adoption(None::<&String>),
        ColdHomeAdoption::ReadClaim
    ));
    assert!(
        matches!(cold_home_adoption(Some(&original)), ColdHomeAdoption::Publish(home)
        if std::ptr::eq(home, &original))
    );
    assert!(matches!(
        cold_home_advance(None::<(&String, bool)>),
        ColdHomeAdvance::Finished
    ));
    assert!(
        matches!(cold_home_advance(Some((&original, false))), ColdHomeAdvance::PublishPending(home)
        if std::ptr::eq(home, &original))
    );
    assert!(
        matches!(cold_home_advance(Some((&original, true))), ColdHomeAdvance::PublishBound(home)
        if std::ptr::eq(home, &original))
    );
}
