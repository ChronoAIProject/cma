use cma_core_store::sandbox_storage::receiver_incarnation_readback::rules::{
    incarnation_field, receiver_binding_matches, receiver_owner_epoch_matches,
    receiver_reservation_epoch, receiver_reservation_fields, ReceiverBound, ReceiverExpected,
    ReceiverRuntime,
};
use cma_core_store::sandbox_storage::receiver_incarnation_readback::rules::{
    receiver_owner_epoch_from_field, receiver_record_highest_epoch, receiver_reservation_is_valid,
    receiver_row_matches_reservation, ReceiverOwnerEpochField, ReceiverReservation,
};
use cma_core_store::sandbox_storage::receiver_incarnation_readback::rules::{
    receiver_refresh_action, receiver_refresh_lease, receiver_refresh_required,
    ReceiverRefreshAction, ReceiverRefreshLease, ReceiverRefreshLeaseMatch,
};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};

#[test]
fn readback_uses_each_operations_exact_phase_field() {
    assert_eq!(
        incarnation_field(OpExecPhase::Executing),
        "op_receiver_incarnation"
    );
    assert_eq!(
        incarnation_field(OpExecPhase::FencingRollback),
        "op_rollback_receiver_incarnation"
    );
}

#[test]
fn reservation_fields_keep_executing_first() {
    assert_eq!(
        receiver_reservation_fields(),
        [
            "op_receiver_incarnation",
            "op_rollback_receiver_incarnation"
        ]
    );
}

#[test]
fn reservation_epoch_advances_past_both_legs() {
    assert_eq!(receiver_reservation_epoch(5, Some(8), Some(11)), Some(12));
    assert_eq!(receiver_reservation_epoch(5, Some(15), Some(11)), Some(16));
    assert_eq!(receiver_reservation_epoch(19, Some(8), Some(11)), Some(19));
    assert_eq!(receiver_reservation_epoch(19, None, None), Some(19));
    assert_eq!(receiver_reservation_epoch(19, Some(i64::MAX), None), None);
    assert_eq!(receiver_reservation_epoch(19, None, Some(i64::MAX)), None);
}

#[test]
fn binding_checks_original_fence_and_full_runtime_identity() {
    let mut expected = ReceiverExpected {
        operation_id: "revive-a",
        current_fence: 17,
        originating_fence: 13,
        phase: OpExecPhase::Executing,
        kind: MajorOpKind::ReviveSandbox,
        owner_member: "member-a",
        runtime_id: "runtime-a",
        runtime_generation: 9,
    };
    let mut bound = ReceiverBound {
        operation_id: "revive-a",
        fence: 13,
        phase: OpExecPhase::Executing,
        record_member: "member-a",
        instance_id: "member-a",
        runtime_id: "runtime-a",
    };
    let retained = ReceiverRuntime {
        sandbox_id: "sbx-a",
        generation: 9,
        home_identity: "home-a",
        boot_id: "boot-a",
    };
    let mut observed = ReceiverRuntime {
        sandbox_id: "sbx-a",
        generation: 9,
        home_identity: "home-a",
        boot_id: "boot-b",
    };
    assert!(!receiver_binding_matches(
        &expected, &bound, &retained, &observed
    ));
    observed.boot_id = "boot-a";
    assert!(receiver_binding_matches(
        &expected, &bound, &retained, &observed
    ));
    bound.fence = 12;
    assert!(!receiver_binding_matches(
        &expected, &bound, &retained, &observed
    ));
    bound.fence = 13;
    expected.phase = OpExecPhase::FencingRollback;
    bound.phase = OpExecPhase::FencingRollback;
    assert!(!receiver_binding_matches(
        &expected, &bound, &retained, &observed
    ));
    bound.fence = 17;
    assert!(receiver_binding_matches(
        &expected, &bound, &retained, &observed
    ));
    bound.instance_id = "member-b";
    assert!(!receiver_binding_matches(
        &expected, &bound, &retained, &observed
    ));
}

#[test]
fn only_revive_and_image_update_refresh_receivers() {
    assert!(receiver_refresh_required(MajorOpKind::ReviveSandbox));
    assert!(receiver_refresh_required(MajorOpKind::UpdateSandboxImage));
    assert!(!receiver_refresh_required(MajorOpKind::RetireSandbox));
    assert!(!receiver_refresh_required(MajorOpKind::ProvisionSandbox));
}

#[test]
fn refresh_requires_the_original_revive_lineage() {
    let previous = ReceiverRefreshLease {
        operation_id: "revive-a",
        kind: MajorOpKind::ReviveSandbox,
        phase: OpExecPhase::Executing,
        fence: 13,
        originating_fence: 11,
        member: "member-a",
        deadline_at_ms: 23,
    };
    let mut current = ReceiverRefreshLease {
        fence: 17,
        ..previous
    };
    assert!(matches!(
        receiver_refresh_lease(&previous, &current),
        ReceiverRefreshLeaseMatch::ReviveSuccessor
    ));
    current.originating_fence = 13;
    assert!(matches!(
        receiver_refresh_lease(&previous, &current),
        ReceiverRefreshLeaseMatch::Refuse
    ));
    current.originating_fence = 11;
    current.deadline_at_ms = 24;
    assert!(matches!(
        receiver_refresh_lease(&previous, &current),
        ReceiverRefreshLeaseMatch::Refuse
    ));
    current.fence = 13;
    assert!(matches!(
        receiver_refresh_lease(&previous, &current),
        ReceiverRefreshLeaseMatch::SameFence
    ));
}

#[test]
fn replacement_fence_or_epoch_requires_a_binding_read() {
    use ReceiverRefreshLeaseMatch::{ReviveSuccessor, SameFence};
    assert!(matches!(
        receiver_refresh_action(SameFence, 9, 8),
        ReceiverRefreshAction::Refuse
    ));
    assert!(matches!(
        receiver_refresh_action(SameFence, 9, 9),
        ReceiverRefreshAction::UseCurrent
    ));
    assert!(matches!(
        receiver_refresh_action(SameFence, 9, 10),
        ReceiverRefreshAction::ReadBinding
    ));
    assert!(matches!(
        receiver_refresh_action(ReviveSuccessor, 9, 9),
        ReceiverRefreshAction::ReadBinding
    ));
}

#[test]
fn owner_epoch_requires_the_row_and_bound_owner() {
    assert!(receiver_owner_epoch_matches(Some(9), 9, 9));
    assert!(!receiver_owner_epoch_matches(Some(8), 9, 9));
    assert!(!receiver_owner_epoch_matches(Some(9), 8, 9));
    assert!(!receiver_owner_epoch_matches(None, 9, 9));
    assert!(!receiver_owner_epoch_matches(Some(-1), u64::MAX, u64::MAX));
}

#[test]
fn reservation_readback_checks_both_rows_before_advancing_the_epoch() {
    use cma_core_store::sandbox_storage::receiver_incarnation_readback::{
        epoch_after_reservations, ReceiverReadbackDecoders,
    };
    use layer2_core::sandbox::SandboxStoreError;
    use mongodb::bson::{doc, Bson};

    let decoders = ReceiverReadbackDecoders {
        incarnation: |row, field| match row.get(field) {
            None => Ok(None),
            Some(Bson::Int64(epoch)) => Ok(Some(*epoch)),
            Some(_) => Err(SandboxStoreError::Corrupt(field.into())),
        },
        highest_epoch: |epoch| Some(*epoch),
        validate_row: |_, _| panic!("reservation readback does not validate a binding"),
        record: |_| panic!("reservation readback does not project a binding"),
        owner_epoch: |_| panic!("reservation readback does not read the installed owner"),
        persisted_status: |_| panic!("reservation readback does not choose a lifecycle status"),
    };
    assert_eq!(
        epoch_after_reservations(
            &doc! {"op_receiver_incarnation": 8_i64, "op_rollback_receiver_incarnation": 11_i64},
            5,
            &decoders
        )
        .unwrap(),
        12
    );
    assert!(matches!(
        epoch_after_reservations(
            &doc! {"op_receiver_incarnation": "invalid", "op_rollback_receiver_incarnation": false},
            5,
            &decoders
        ),
        Err(SandboxStoreError::Corrupt(field)) if field == "op_receiver_incarnation"
    ));
    assert!(matches!(
        epoch_after_reservations(
            &doc! {"op_receiver_incarnation": i64::MAX, "op_rollback_receiver_incarnation": false},
            5,
            &decoders
        ),
        Err(SandboxStoreError::Corrupt(field)) if field == "op_rollback_receiver_incarnation"
    ));
    assert!(matches!(
        epoch_after_reservations(
            &doc! {"op_rollback_receiver_incarnation": i64::MAX},
            5,
            &decoders
        ),
        Err(SandboxStoreError::Corrupt(error)) if error == "Sandbox receiver epoch is exhausted"
    ));
}

#[test]
fn reservation_record_requires_an_advancing_positive_epoch() {
    let mut reservation = ReceiverReservation {
        operation_id: "revive-a",
        operation_fence: 13,
        member: "member-a",
        revision: 0,
        generation: 9,
        predecessor_epoch: Some(9),
        reserved_epoch: Some(10),
    };
    assert!(receiver_reservation_is_valid(&reservation));
    reservation.reserved_epoch = Some(9);
    assert!(!receiver_reservation_is_valid(&reservation));
    reservation.reserved_epoch = None;
    assert!(receiver_reservation_is_valid(&reservation));
    reservation.predecessor_epoch = Some(0);
    assert!(!receiver_reservation_is_valid(&reservation));
    reservation.predecessor_epoch = None;
    reservation.reserved_epoch = Some(0);
    assert!(!receiver_reservation_is_valid(&reservation));
    reservation.reserved_epoch = Some(1);
    assert!(receiver_reservation_is_valid(&reservation));
    reservation.generation = 0;
    assert!(!receiver_reservation_is_valid(&reservation));
    reservation.generation = 9;
    reservation.revision = -1;
    assert!(!receiver_reservation_is_valid(&reservation));
    reservation.revision = 0;
    reservation.member = "";
    assert!(!receiver_reservation_is_valid(&reservation));
}

#[test]
fn owner_epoch_field_accepts_only_positive_bson_integers() {
    assert_eq!(
        receiver_owner_epoch_from_field(ReceiverOwnerEpochField::Absent),
        Ok(None)
    );
    assert_eq!(
        receiver_owner_epoch_from_field(ReceiverOwnerEpochField::Int32(1)),
        Ok(Some(1))
    );
    assert_eq!(
        receiver_owner_epoch_from_field(ReceiverOwnerEpochField::Int64(4294967296)),
        Ok(Some(4294967296))
    );
    assert_eq!(
        receiver_owner_epoch_from_field(ReceiverOwnerEpochField::Other),
        Err(())
    );
    assert_eq!(
        receiver_owner_epoch_from_field(ReceiverOwnerEpochField::Int32(0)),
        Err(())
    );
    assert_eq!(
        receiver_owner_epoch_from_field(ReceiverOwnerEpochField::Int64(-1)),
        Err(())
    );
}

#[test]
fn receiver_record_uses_the_greatest_observed_epoch() {
    assert_eq!(receiver_record_highest_epoch(None, None, None), None);
    assert_eq!(
        receiver_record_highest_epoch(Some(13), Some(17), Some(25)),
        Some(25)
    );
    assert_eq!(
        receiver_record_highest_epoch(Some(13), Some(27), Some(25)),
        Some(27)
    );
    assert_eq!(
        receiver_record_highest_epoch(Some(31), None, Some(25)),
        Some(31)
    );
    assert_eq!(
        receiver_record_highest_epoch(Some(i64::MIN), None, None),
        Some(i64::MIN)
    );
    assert_eq!(
        receiver_record_highest_epoch(None, Some(17), Some(i64::MAX)),
        Some(i64::MAX)
    );
}

#[test]
fn receiver_row_requires_exact_home_revision_and_recorded_runtime() {
    assert!(receiver_row_matches_reservation(
        "home-a",
        3,
        "runtime-a",
        "home-a",
        3,
        None
    ));
    assert!(receiver_row_matches_reservation(
        "home-a",
        3,
        "runtime-a",
        "home-a",
        3,
        Some("runtime-a")
    ));
    assert!(!receiver_row_matches_reservation(
        "home-a",
        3,
        "runtime-a",
        "home-b",
        3,
        None
    ));
    assert!(!receiver_row_matches_reservation(
        "home-a",
        3,
        "runtime-a",
        "home-a",
        4,
        None
    ));
    assert!(!receiver_row_matches_reservation(
        "home-a",
        3,
        "runtime-a",
        "home-a",
        3,
        Some("runtime-b")
    ));
    assert!(receiver_row_matches_reservation(
        "home-a",
        -1,
        "runtime-a",
        "home-a",
        u64::MAX,
        None
    ));
}

#[test]
fn watermark_only_falls_back_with_a_recorded_predecessor() {
    use cma_core_store::sandbox_storage::receiver_incarnation_readback::rules::{
        receiver_durable_epoch, ReceiverWatermark, ReceiverWatermarkRefusal,
    };

    assert!(matches!(
        receiver_durable_epoch(ReceiverWatermark::Absent, None),
        Ok(0)
    ));
    assert!(matches!(
        receiver_durable_epoch(ReceiverWatermark::Unobserved, None),
        Err(ReceiverWatermarkRefusal::Missing)
    ));
    assert!(matches!(
        receiver_durable_epoch(ReceiverWatermark::Unobserved, Some(8)),
        Ok(0)
    ));
    assert!(matches!(
        receiver_durable_epoch(
            ReceiverWatermark::Present {
                retired: true,
                epoch: 9
            },
            None
        ),
        Err(ReceiverWatermarkRefusal::Retired)
    ));
    assert!(matches!(
        receiver_durable_epoch(
            ReceiverWatermark::Present {
                retired: true,
                epoch: 9
            },
            Some(8)
        ),
        Ok(9)
    ));
    assert!(matches!(
        receiver_durable_epoch(
            ReceiverWatermark::Present {
                retired: false,
                epoch: u64::MAX
            },
            None
        ),
        Ok(u64::MAX)
    ));
}

#[test]
fn owner_epoch_advances_to_the_reserved_floor_or_refuses_exhaustion() {
    use cma_core_store::sandbox_storage::receiver_incarnation_readback::rules::receiver_next_owner_epoch;

    assert_eq!(receiver_next_owner_epoch(0, None), Some(1));
    assert_eq!(receiver_next_owner_epoch(7, Some(15)), Some(15));
    assert_eq!(receiver_next_owner_epoch(7, Some(6)), Some(8));
    assert_eq!(
        receiver_next_owner_epoch(i64::MAX - 1, None),
        Some(i64::MAX)
    );
    assert_eq!(receiver_next_owner_epoch(i64::MAX, Some(15)), None);
}

#[test]
fn durable_binding_returns_only_the_sandbox_for_the_exact_owner() {
    use cma_core_store::sandbox_storage::receiver_incarnation_readback::rules::{
        receiver_bound_sandbox, ReceiverOwnerIdentity,
    };

    let binding = || ReceiverOwnerIdentity {
        protocol: 1,
        instance_id: "owner-a",
        epoch: 9,
        runtime: ReceiverRuntime {
            sandbox_id: "sandbox-a",
            generation: 3,
            home_identity: "home-a",
            boot_id: "boot-a",
        },
    };
    let stored = binding();
    let mut observed = binding();
    assert_eq!(
        receiver_bound_sandbox(&stored, &observed),
        Some("sandbox-a")
    );

    observed.protocol = 2;
    assert_eq!(receiver_bound_sandbox(&stored, &observed), None);
    observed = binding();
    observed.instance_id = "owner-b";
    assert_eq!(receiver_bound_sandbox(&stored, &observed), None);
    observed = binding();
    observed.epoch = 10;
    assert_eq!(receiver_bound_sandbox(&stored, &observed), None);
    observed = binding();
    observed.runtime.sandbox_id = "sandbox-b";
    assert_eq!(receiver_bound_sandbox(&stored, &observed), None);
    observed = binding();
    observed.runtime.generation = 4;
    assert_eq!(receiver_bound_sandbox(&stored, &observed), None);
    observed = binding();
    observed.runtime.home_identity = "home-b";
    assert_eq!(receiver_bound_sandbox(&stored, &observed), None);
    observed = binding();
    observed.runtime.boot_id = "boot-b";
    assert_eq!(receiver_bound_sandbox(&stored, &observed), None);
}

#[test]
fn bound_row_checks_epoch_before_the_exact_bson_owner() {
    use cma_core_store::{
        sandbox_storage::receiver_incarnation_readback::{
            rules::receiver_owner_read_plan, ReceiverReadbackDecoders, ReceiverReadbackRecord,
        },
        CoreStore,
    };
    use cma_operation_runner::fenced_timeout::{
        OperationContext, OperationResource, QuiescenceTarget,
    };
    use layer2_core::{sandbox::SandboxStoreError, SandboxId};
    use layer3_adapter::{
        owner_protocol::{SandboxTransportOwner, OWNER_PROTOCOL_VERSION},
        wire::v4::RuntimeIdentity,
        RuntimeHandle,
    };
    use mongodb::bson::{self, doc, Bson};

    let mut ctx = OperationContext {
        sandbox_id: SandboxId("sbx-a".into()),
        resource: OperationResource::Sandbox,
        lease: bson::deserialize_from_document(doc! {
            "op_id": "revive-a", "op_kind": "revive_sandbox", "op_fence": 13_i64,
            "owner_member": "member-a", "lease_until_ms": 100_i64,
            "deadline_at_ms": 200_i64, "phase": "executing",
        })
        .unwrap(),
        owner_epoch: 9,
        runtime_generation: 7,
        attempt: 3,
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: "runtime-a".into(),
            boot_id: "boot-a".into(),
            home_identity: "home-a".into(),
        },
    };
    let owner = SandboxTransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        instance_id: "member-a".into(),
        epoch: 9,
        runtime: RuntimeIdentity {
            sandbox_id: "sbx-a".into(),
            generation: 7,
            home_identity: "home-a".into(),
            boot_id: "boot-a".into(),
        },
    };
    let bound = bson::serialize_to_bson(&owner).unwrap();
    let mut row = doc! { "owner_epoch": "invalid", "op_rollback_receiver_incarnation": &bound };
    let decoders = ReceiverReadbackDecoders {
        incarnation: |row, field| {
            row.get(field)
                .cloned()
                .map(|binding| {
                    bson::deserialize_from_bson::<SandboxTransportOwner>(binding)
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
                })
                .transpose()
        },
        validate_row: |_, _| Ok(()),
        record: |owner| ReceiverReadbackRecord {
            operation_id: "revive-a",
            operation_fence: 13,
            phase: OpExecPhase::Executing,
            member: "member-a",
            runtime_id: "runtime-a",
            owner: Some(owner),
        },
        owner_epoch: |row| match row.get("owner_epoch") {
            Some(Bson::Int64(epoch)) => Ok(Some(*epoch)),
            _ => Err(SandboxStoreError::Corrupt(
                "invalid fixture owner epoch".into(),
            )),
        },
        highest_epoch: |_| panic!("bound owner read does not allocate a new epoch"),
        persisted_status: |_| panic!("bound owner read from a row does not build a query"),
    };
    let handle = RuntimeHandle::new("runtime-a");
    let check = |row: &bson::Document, ctx: &OperationContext| {
        CoreStore::bound_receiver_matches_row(row, ctx, &handle, &owner.runtime, &decoders)
    };
    assert!(!check(&row, &ctx).unwrap());
    row.insert("op_receiver_incarnation", bound.clone());
    ctx.owner_epoch = i64::MAX as u64 + 1;
    assert!(
        matches!(check(&row, &ctx), Err(SandboxStoreError::Corrupt(message))
        if message == "invalid fixture owner epoch")
    );

    row.insert("owner_epoch", 9_i64);
    assert!(
        matches!(check(&row, &ctx), Err(SandboxStoreError::Corrupt(message))
        if message == "Sandbox owner epoch exceeds the BSON integer range")
    );
    ctx.owner_epoch = 9;
    assert!(!check(&row, &ctx).unwrap());
    row.insert("sandbox_receiver_owner", "wrong stored BSON shape");
    assert!(!check(&row, &ctx).unwrap());
    row.insert("sandbox_receiver_owner", bound);
    assert!(check(&row, &ctx).unwrap());

    row.insert("owner_epoch", 8_i64);
    assert!(!check(&row, &ctx).unwrap());
    assert_eq!(
        receiver_owner_read_plan(Some(i64::MAX), i64::MAX as u64, i64::MAX as u64),
        Ok(true)
    );
}

#[test]
fn reservation_decoder_preserves_phase_order_and_first_refusal() {
    use cma_core_store::sandbox_storage::receiver_incarnation_readback::{
        epoch_after_reservations, ReceiverReadbackDecoders,
    };
    use layer2_core::sandbox::SandboxStoreError;
    use mongodb::bson::{doc, Bson};
    use std::cell::RefCell;

    thread_local! {
        static CALLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }
    let decoders = ReceiverReadbackDecoders {
        incarnation: |row, field| {
            CALLS.with(|calls| calls.borrow_mut().push(field.into()));
            match row.get(field) {
                None => Ok(None),
                Some(Bson::Int64(epoch)) => Ok(Some(*epoch)),
                _ => Err(SandboxStoreError::Corrupt(field.into())),
            }
        },
        highest_epoch: |epoch| {
            CALLS.with(|calls| calls.borrow_mut().push(format!("epoch {epoch}")));
            Some(*epoch)
        },
        validate_row: |_, _| panic!("reservation read does not validate a binding"),
        record: |_| panic!("reservation read does not project a binding"),
        owner_epoch: |_| panic!("reservation read does not read an installed owner"),
        persisted_status: |_| panic!("reservation read does not build a phase query"),
    };
    let executing = "op_receiver_incarnation";
    let rollback = "op_rollback_receiver_incarnation";
    let read = |row| {
        let result = epoch_after_reservations(&row, 5, &decoders);
        let calls = CALLS.with(|calls| calls.replace(Vec::new()));
        (result, calls)
    };

    let (result, calls) = read(doc! {executing: 8_i64, rollback: 11_i64});
    assert_eq!(result.unwrap(), 12);
    assert_eq!(calls, [executing, rollback, "epoch 8", "epoch 11"]);
    let (result, calls) = read(doc! {rollback: 11_i64});
    assert_eq!(result.unwrap(), 12);
    assert_eq!(calls, [executing, rollback, "epoch 11"]);
    let (result, calls) = read(doc! {executing: "invalid", rollback: "invalid"});
    assert!(matches!(result, Err(SandboxStoreError::Corrupt(field)) if field == executing));
    assert_eq!(calls, [executing]);
    let (result, calls) = read(doc! {executing: i64::MAX, rollback: "invalid"});
    assert!(matches!(result, Err(SandboxStoreError::Corrupt(field)) if field == rollback));
    assert_eq!(calls, [executing, rollback]);
}

#[test]
fn decoded_receiver_only_validates_the_present_record() {
    use cma_core_store::sandbox_storage::receiver_incarnation_readback::rules::match_decoded_receiver;

    let check = |record: &str| {
        assert_eq!(record, "bound-owner");
        Ok::<_, &str>(true)
    };
    assert_eq!(
        match_decoded_receiver(Ok(Some("bound-owner")), check),
        Ok(true)
    );
    assert_eq!(
        match_decoded_receiver(Ok(None), |_: &str| -> Result<bool, &str> {
            panic!("an absent reservation cannot name a bound receiver")
        }),
        Ok(false)
    );
    assert_eq!(
        match_decoded_receiver(Err("invalid BSON"), |_: &str| -> Result<bool, &str> {
            panic!("a refused decoder cannot name a bound receiver")
        }),
        Err("invalid BSON")
    );
    assert_eq!(
        match_decoded_receiver(Ok(Some("wrong owner")), |record| { Err(record) }),
        Err("wrong owner")
    );
}

#[test]
fn bound_owner_read_preserves_the_original_authorized_result() {
    use cma_core_store::sandbox_storage::receiver_incarnation_readback::rules::read_receiver_if_authorized;

    assert_eq!(
        read_receiver_if_authorized(false, || -> Result<bool, &str> {
            panic!("an unqualified binding cannot read the owner")
        }),
        Ok(false)
    );
    assert_eq!(
        read_receiver_if_authorized(true, || Ok::<_, &str>(true)),
        Ok(true)
    );
    assert_eq!(
        read_receiver_if_authorized(true, || Ok::<_, &str>(false)),
        Ok(false)
    );
    assert_eq!(
        read_receiver_if_authorized(true, || Err("invalid stored epoch")),
        Err("invalid stored epoch")
    );
}

#[test]
fn refresh_checks_lease_and_target_before_replacement_binding() {
    use cma_core_store::sandbox_storage::receiver_incarnation_readback::rules::receiver_refresh_claim_action;
    use std::cell::RefCell;

    let seen = RefCell::new(Vec::new());
    let renewal = |valid| {
        seen.borrow_mut().push("same-fence lease");
        valid
    };
    let target = |matches| {
        seen.borrow_mut().push("resource and target");
        matches
    };
    let action = receiver_refresh_claim_action(
        ReceiverRefreshLeaseMatch::Refuse,
        9,
        10,
        || renewal(true),
        || target(true),
    );
    assert!(matches!(action, ReceiverRefreshAction::Refuse));
    assert!(seen.borrow().is_empty());
    let action = receiver_refresh_claim_action(
        ReceiverRefreshLeaseMatch::SameFence,
        9,
        10,
        || renewal(false),
        || target(true),
    );
    assert!(matches!(action, ReceiverRefreshAction::Refuse));
    assert_eq!(seen.replace(Vec::new()), ["same-fence lease"]);
    let action = receiver_refresh_claim_action(
        ReceiverRefreshLeaseMatch::SameFence,
        9,
        9,
        || renewal(true),
        || target(true),
    );
    assert!(matches!(action, ReceiverRefreshAction::UseCurrent));
    assert_eq!(
        seen.replace(Vec::new()),
        ["same-fence lease", "resource and target"]
    );
    let action = receiver_refresh_claim_action(
        ReceiverRefreshLeaseMatch::ReviveSuccessor,
        9,
        9,
        || renewal(false),
        || target(true),
    );
    assert!(matches!(action, ReceiverRefreshAction::ReadBinding));
    assert_eq!(seen.replace(Vec::new()), ["resource and target"]);
    let action = receiver_refresh_claim_action(
        ReceiverRefreshLeaseMatch::ReviveSuccessor,
        9,
        10,
        || renewal(false),
        || target(false),
    );
    assert!(matches!(action, ReceiverRefreshAction::Refuse));
    assert_eq!(seen.replace(Vec::new()), ["resource and target"]);
}

#[test]
fn the_lineage_keeps_every_field_of_the_held_lease() {
    use cma_core_store::sandbox_storage::receiver_incarnation_readback::rules::refresh_lease;
    use mongodb::bson::{self, doc};

    let held: cma_sandbox_domain::lease::ActiveOpLease = bson::deserialize_from_document(doc! {
        "op_id": "revive-a", "op_kind": "revive_sandbox", "op_fence": 13_i64,
        "admitted_fence": 11_i64, "owner_member": "member-a", "lease_until_ms": 100_i64,
        "deadline_at_ms": 200_i64, "phase": "executing",
    })
    .unwrap();
    let lease = refresh_lease(held.observe());
    assert_eq!((lease.operation_id, lease.member), ("revive-a", "member-a"));
    assert_eq!(lease.kind, MajorOpKind::ReviveSandbox);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert_eq!((lease.fence, lease.originating_fence), (13, 11));
    assert_eq!(lease.deadline_at_ms, 200);
}

#[test]
fn an_owner_is_compared_with_every_stored_field() {
    use cma_core_store::sandbox_storage::receiver_incarnation_readback::receiver_owner_identity;
    use layer3_adapter::{
        owner_protocol::{SandboxTransportOwner, OWNER_PROTOCOL_VERSION},
        wire::v4::RuntimeIdentity,
    };

    let owner = SandboxTransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        instance_id: "member-a".into(),
        epoch: 9,
        runtime: RuntimeIdentity {
            sandbox_id: "sbx-a".into(),
            generation: 7,
            home_identity: "home-a".into(),
            boot_id: "boot-a".into(),
        },
    };
    let identity = receiver_owner_identity(&owner);
    assert_eq!(
        (identity.protocol, identity.instance_id, identity.epoch),
        (OWNER_PROTOCOL_VERSION, "member-a", 9)
    );
    let runtime = identity.runtime;
    assert_eq!((runtime.sandbox_id, runtime.generation), ("sbx-a", 7));
    assert_eq!(
        (runtime.home_identity, runtime.boot_id),
        ("home-a", "boot-a")
    );
}

#[test]
fn a_negative_recorded_fence_keeps_the_standard_error() {
    use cma_core_store::{
        sandbox_storage::receiver_incarnation_readback::{
            ReceiverReadbackDecoders, ReceiverReadbackRecord,
        },
        CoreStore,
    };
    use cma_operation_runner::fenced_timeout::{
        OperationContext, OperationResource, QuiescenceTarget,
    };
    use layer2_core::{sandbox::SandboxStoreError, SandboxId};
    use layer3_adapter::{
        owner_protocol::{SandboxTransportOwner, OWNER_PROTOCOL_VERSION},
        wire::v4::RuntimeIdentity,
        RuntimeHandle,
    };
    use mongodb::bson::{self, doc};

    let ctx = OperationContext {
        sandbox_id: SandboxId("sbx-a".into()),
        resource: OperationResource::Sandbox,
        lease: bson::deserialize_from_document(doc! {
            "op_id": "revive-a", "op_kind": "revive_sandbox", "op_fence": 13_i64,
            "owner_member": "member-a", "lease_until_ms": 100_i64,
            "deadline_at_ms": 200_i64, "phase": "executing",
        })
        .unwrap(),
        owner_epoch: 9,
        runtime_generation: 7,
        attempt: 3,
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: "runtime-a".into(),
            boot_id: "boot-a".into(),
            home_identity: "home-a".into(),
        },
    };
    let decoders = ReceiverReadbackDecoders {
        incarnation: |_, _| {
            Ok(Some(SandboxTransportOwner {
                protocol: OWNER_PROTOCOL_VERSION,
                instance_id: "member-a".into(),
                epoch: 9,
                runtime: RuntimeIdentity {
                    sandbox_id: "sbx-a".into(),
                    generation: 7,
                    home_identity: "home-a".into(),
                    boot_id: "boot-a".into(),
                },
            }))
        },
        validate_row: |_, _| Ok(()),
        record: |owner| ReceiverReadbackRecord {
            operation_id: "revive-a",
            operation_fence: -1,
            phase: OpExecPhase::Executing,
            member: "member-a",
            runtime_id: "runtime-a",
            owner: Some(owner),
        },
        highest_epoch: |_| panic!("a readback reserves no epoch"),
        owner_epoch: |_| panic!("an invalid fence is refused before the epoch is read"),
        persisted_status: |_| panic!("the row was already selected"),
    };
    let receiver = RuntimeIdentity {
        sandbox_id: "sbx-a".into(),
        generation: 7,
        home_identity: "home-a".into(),
        boot_id: "boot-a".into(),
    };
    let handle = RuntimeHandle::new("runtime-a");
    let expected = u64::try_from(-1_i64).unwrap_err().to_string();
    assert!(matches!(
        CoreStore::bound_receiver_matches_row(&doc! {}, &ctx, &handle, &receiver, &decoders),
        Err(SandboxStoreError::Corrupt(error)) if error == expected
    ));
}
