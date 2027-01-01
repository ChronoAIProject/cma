use super::retained_decisions::sandbox;
use super::retained_revive_readback::unreachable_session;
use cma_core_store::sandbox_transactions::operator_retirement::{
    create_guard_answer, require_clear_create_effects, CreateGuard, OperatorRetirementRecords,
};
use cma_core_store::sandbox_transactions::operator_retirement_rules::{
    adopted_create_rollback, create_dispatch_clear, create_dispatch_plan, create_guard_clear,
    creates_sandbox, operator_predecessor_clear, CreateGuardFacts, CreateRollback, CredentialOwner,
    GuardEvidence, MintMarker, PredecessorRefusal,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{store::SandboxStoreError, Sandbox, SandboxStatus};
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

#[test]
fn only_the_expected_record_without_other_work_is_clear() {
    for unchanged in [false, true] {
        for provision in [false, true] {
            for cleanup in [false, true] {
                let clear = |retiring: Result<bool, &'static str>| {
                    let read = std::cell::Cell::new(false);
                    let result = operator_predecessor_clear(
                        1,
                        if unchanged { 1 } else { 2 },
                        |current, expected| current == expected,
                        provision,
                        cleanup,
                        || {
                            read.set(true);
                            retiring
                        },
                    );
                    (result, read.get())
                };
                // An earlier conflict wins, and the retirement action is not read.
                let expected = (unchanged, provision, cleanup) == (true, false, false);
                for (retiring, result) in [
                    (Ok(false), Ok(())),
                    (Ok(true), Err(PredecessorRefusal::Conflict)),
                    (
                        Err("malformed"),
                        Err(PredecessorRefusal::Unreadable("malformed")),
                    ),
                ] {
                    if expected {
                        assert_eq!(clear(retiring), (result, true));
                    } else {
                        assert_eq!(clear(retiring), (Err(PredecessorRefusal::Conflict), false));
                    }
                }
            }
        }
    }
    assert!(creates_sandbox(MajorOpKind::ProvisionSandbox));
    assert!(creates_sandbox(MajorOpKind::ClaimPreparedSandbox));
    for other in [
        MajorOpKind::PauseSandbox,
        MajorOpKind::ReviveSandbox,
        MajorOpKind::UpdateSandboxImage,
        MajorOpKind::RetireSandbox,
    ] {
        assert!(!creates_sandbox(other));
    }
}

fn rollback() -> CreateRollback<'static> {
    CreateRollback {
        status: SandboxStatus::Provisioning,
        kind: MajorOpKind::ProvisionSandbox,
        phase: OpExecPhase::FencingRollback,
        detached_authority: true,
        dispatch_operation: Some("create-a"),
        dispatch_origin: Some(5),
        operation: "create-a",
        origin: 5,
    }
}

#[test]
fn a_rollback_adopts_only_its_own_allocation() {
    assert!(adopted_create_rollback(&rollback()));
    let changes: [fn(&mut CreateRollback<'static>); 9] = [
        |create| create.status = SandboxStatus::Active,
        |create| create.kind = MajorOpKind::ClaimPreparedSandbox,
        |create| create.phase = OpExecPhase::Executing,
        |create| create.detached_authority = false,
        |create| create.dispatch_operation = None,
        |create| create.dispatch_operation = Some("create-b"),
        |create| create.dispatch_origin = None,
        |create| create.dispatch_origin = Some(6),
        |create| {
            create.dispatch_origin = Some(-1);
            create.origin = u64::MAX;
        },
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut create = rollback();
        change(&mut create);
        assert!(!adopted_create_rollback(&create), "change {index}");
    }

    for (allocation, home) in [(true, false), (false, true), (true, true), (false, false)] {
        assert_eq!(
            create_dispatch_plan(&rollback(), allocation, home),
            Some(true)
        );
        let ordinary = if allocation || home {
            None
        } else {
            Some(false)
        };
        for foreign in [
            CreateRollback {
                dispatch_operation: Some("create-b"),
                ..rollback()
            },
            CreateRollback {
                dispatch_origin: Some(6),
                ..rollback()
            },
        ] {
            assert_eq!(create_dispatch_plan(&foreign, allocation, home), ordinary);
        }
    }
    let finished = CreateRollback {
        status: SandboxStatus::Active,
        ..rollback()
    };
    assert_eq!(create_dispatch_plan(&finished, true, true), Some(false));

    let provisioning = SandboxStatus::Provisioning;
    for kind in [
        MajorOpKind::ProvisionSandbox,
        MajorOpKind::ClaimPreparedSandbox,
    ] {
        for (allocation, home) in [(false, true), (true, false), (true, true)] {
            assert!(!create_dispatch_clear(
                provisioning,
                kind,
                false,
                allocation,
                home
            ));
            assert!(create_dispatch_clear(
                provisioning,
                kind,
                true,
                allocation,
                home
            ));
            assert!(create_dispatch_clear(
                SandboxStatus::Active,
                kind,
                false,
                allocation,
                home
            ));
        }
        assert!(create_dispatch_clear(
            provisioning,
            kind,
            false,
            false,
            false
        ));
    }
}

#[test]
fn a_minted_credential_must_be_settled_or_adopted() {
    let stored = |status, prepared| GuardEvidence::Stored {
        debt_key: "debt-a",
        status,
        prepared,
    };
    let clear = |guard, marker, in_flight, credential, adopted_rollback| {
        create_guard_clear(&CreateGuardFacts {
            guard,
            marker,
            status: if in_flight {
                SandboxStatus::Provisioning
            } else {
                SandboxStatus::Active
            },
            kind: MajorOpKind::ProvisionSandbox,
            credential,
            adopted_rollback,
        })
    };
    let managed = CredentialOwner::Managed;
    // Nothing was minted.
    assert!(clear(
        GuardEvidence::Missing,
        MintMarker::Absent,
        false,
        managed,
        false
    ));
    for supplied in [CredentialOwner::Provided, CredentialOwner::Binding] {
        assert!(clear(
            GuardEvidence::Missing,
            MintMarker::Absent,
            true,
            supplied,
            false
        ));
    }
    // A running managed Create, or a recorded mint, needs its guard row.
    for running in [managed, CredentialOwner::ManagedConnection] {
        assert!(!clear(
            GuardEvidence::Missing,
            MintMarker::Absent,
            true,
            running,
            true
        ));
    }
    for marker in [MintMarker::Key("debt-a"), MintMarker::Invalid] {
        assert!(!clear(
            GuardEvidence::Missing,
            marker,
            false,
            CredentialOwner::Provided,
            true
        ));
    }
    assert!(!clear(
        GuardEvidence::Refused,
        MintMarker::Absent,
        false,
        CredentialOwner::Provided,
        true
    ));

    let pending = Some("guard_pending");
    let settled = Some("settled");
    for (status, prepared, marker, adopted, expected) in [
        (pending, false, MintMarker::Absent, false, true),
        (settled, false, MintMarker::Absent, false, true),
        (settled, true, MintMarker::Key("debt-a"), false, true),
        (pending, true, MintMarker::Key("debt-a"), true, true),
        (pending, true, MintMarker::Key("debt-a"), false, false),
        (settled, true, MintMarker::Key("debt-b"), true, false),
        (settled, true, MintMarker::Absent, true, false),
        (settled, false, MintMarker::Key("debt-a"), true, false),
        (settled, false, MintMarker::Invalid, true, false),
        (Some("unknown"), false, MintMarker::Absent, true, false),
        (None, false, MintMarker::Absent, true, false),
    ] {
        assert_eq!(
            clear(stored(status, prepared), marker, true, managed, adopted),
            expected
        );
    }
}

/// The credential guard that the check finds. Nothing else is read.
struct Guard(fn() -> mongodb::error::Result<CreateGuard>);

impl OperatorRetirementRecords for Guard {
    fn readable_versions(&self) -> Document {
        doc! { "$in": [1_i64] }
    }

    fn decode_sandbox(&self, _row: &Document) -> Result<Sandbox, SandboxStoreError> {
        panic!("no Sandbox row was read")
    }

    fn has_retirement_action(&self, _row: &Document) -> Result<bool, SandboxStoreError> {
        panic!("no Sandbox row was read")
    }

    fn has_detached_authority(&self, row: &Document) -> bool {
        row.contains_key("warm_pool_v2_detached_authority")
    }

    fn create_guard<'a>(
        &'a self,
        _session: &'a mut ClientSession,
        _current: &'a Sandbox,
        create: &'a ActiveOpLease,
    ) -> BoxFuture<'a, mongodb::error::Result<CreateGuard>> {
        assert_eq!(create.op_id, "create-a");
        Box::pin(async { (self.0)() })
    }
}

#[tokio::test]
async fn an_unsettled_create_keeps_its_sandbox() {
    let (_, store, mut session) = unreachable_session().await;
    let unread = Guard(|| panic!("no guard was read"));
    assert!(matches!(
        store
            .check_operator_retirement(&unread, &mut session, &sandbox())
            .await,
        Err(ApplyError::Driver(_))
    ));

    // A Sandbox that is no longer created has no Create effect to settle.
    let mut created = sandbox();
    created.hydrate_operation_lease(None);
    assert!(
        require_clear_create_effects(&unread, &mut session, &doc! {}, &created)
            .await
            .is_ok()
    );

    created.status = SandboxStatus::Provisioning;
    created.hydrate_operation_lease(Some(
        ActiveOpLease::successor(
            None,
            "create-a".into(),
            MajorOpKind::ProvisionSandbox,
            "member-a".into(),
            0,
        )
        .unwrap(),
    ));
    for field in ["op_create_allocation_dispatch", "op_create_home_dispatch"] {
        assert!(matches!(
            require_clear_create_effects(
                &unread,
                &mut session,
                &doc! { field: { "op_id": "create-a" } },
                &created,
            )
            .await,
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        ));
    }
    let failed = Guard(|| Err(mongodb::error::Error::custom("no reply")));
    assert!(matches!(
        require_clear_create_effects(&failed, &mut session, &doc! {}, &created).await,
        Err(ApplyError::Driver(_))
    ));
    let refused = Guard(|| Ok(CreateGuard::Refused));
    assert!(matches!(
        require_clear_create_effects(&refused, &mut session, &doc! {}, &created).await,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));

    let mut takeover = created
        .operation_lease()
        .unwrap()
        .take_over("member-b".into(), 1)
        .unwrap();
    takeover.phase = OpExecPhase::FencingRollback;
    assert_eq!(takeover.originating_fence(), 1);
    assert_eq!(takeover.op_fence, 2);
    created.hydrate_operation_lease(Some(takeover));

    let prepared = Guard(|| {
        Ok(CreateGuard::Stored {
            debt_key: "fixture-guard".into(),
            row: doc! { "status": "guard_pending", "prepared": {} },
        })
    });
    let stored = |operation: &str, fence: i64| {
        doc! {
            "op_create_allocation_dispatch": { "op_id": operation, "origin_fence": fence },
            "op_create_home_dispatch": {},
            "warm_pool_v2_detached_authority": {},
            "mint_dispatch_guard_key": "fixture-guard",
        }
    };
    let matching = stored("create-a", 1);
    assert!(
        require_clear_create_effects(&prepared, &mut session, &matching, &created)
            .await
            .is_ok()
    );
    for foreign in [stored("create-a", 2), stored("create-b", 1)] {
        assert!(matches!(
            require_clear_create_effects(&unread, &mut session, &foreign, &created).await,
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        ));
    }
}

#[test]
fn a_retirement_guard_preserves_the_exact_read_answer() {
    use cma_core_store::guarded::GuardedWriteError;
    use cma_core_store::outbox_debt_storage::WriterError;
    use mongodb::error::Error;

    let key = "fixture-guard".to_owned();
    let row = doc! {"debt_key": &key, "status": "guard_pending"};
    let found = create_guard_answer(key.clone(), Ok(row.clone())).unwrap();
    assert!(matches!(
        found,
        CreateGuard::Stored { debt_key, row: stored } if debt_key == key && stored == row
    ));
    assert!(matches!(
        create_guard_answer(key.clone(), Err(WriterError::Missing)).unwrap(),
        CreateGuard::Missing
    ));
    for refusal in [
        WriterError::Invalid("fixture"),
        WriterError::StaleFence,
        WriterError::Superseded,
        WriterError::DuplicateConflict,
    ] {
        assert!(matches!(
            create_guard_answer(key.clone(), Err(refusal)).unwrap(),
            CreateGuard::Refused
        ));
    }
    assert!(matches!(
        WriterError::from(GuardedWriteError::Invalid("fixture fence".to_owned())),
        WriterError::Invalid("lifecycle fence")
    ));
    let original = Error::custom("fixture read failed");
    let writer_error = WriterError::from(GuardedWriteError::Mongo(original));
    let Err(observed) = create_guard_answer(key, Err(writer_error)) else {
        panic!("the driver error must be returned");
    };
    assert_eq!(observed.get_custom::<&str>(), Some(&"fixture read failed"));
}
