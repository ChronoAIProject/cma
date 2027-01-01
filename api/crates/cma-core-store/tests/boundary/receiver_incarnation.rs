use super::operation_phase::Unanswered;
use super::retained_revive_readback::revive;
use cma_core_store::sandbox_storage::receiver_incarnation_readback::rules::{
    ReceiverOwnerEpochField, ReceiverRuntime, ReceiverWatermark,
};
use cma_core_store::sandbox_storage::receiver_incarnation_readback::{
    epoch_after_reservations, CURRENT_OWNER, EXECUTING, ROLLBACK,
};
use cma_core_store::sandbox_transactions::operation_phase::SandboxPhaseStore as _;
use cma_core_store::sandbox_transactions::receiver_incarnation::{
    exact_field, incarnation_guard, incarnation_receipt, owner_epoch_error, owner_epoch_field,
    read_epoch, read_incarnation, staged_step, IncarnationWrite, ReceiverIncarnation,
    ReceiverIncarnationTarget, ReceiverStore,
};
use cma_core_store::sandbox_transactions::receiver_incarnation_rules::{
    boot_matches_reservation, bound_row_matches, confirmed_record, expected_receiver_epoch,
    field_guard, next_reserved_epoch, other_incarnation_field, receiver_owner_epoch,
    receiver_receipt, reservation_admitted, reserved_generation, same_receiver_leg,
    same_reserved_runtime, BoundBoot, EpochExhausted, EpochOutOfRange, FieldGuard, HomeEpoch,
    OwnerEpochRefusal, ReceiverClaim, ReceiverOperation, ReceiverReceipt, ReceiverStep,
};
use cma_core_store::work_schema::numbered_phase::operation_phase_filter;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationResource};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use layer2_core::sandbox::lifecycle::SandboxStatus;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::owner_protocol::{
    SandboxOwnerRecord, SandboxOwnerWatermark, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
};
use layer3_adapter::wire::v4::RuntimeIdentity;
use mongodb::bson::{self, doc, oid::ObjectId, raw::cstr, spec::BinarySubtype, Bson, Document};
use mongodb::bson::{Binary, JavaScriptCodeWithScope, Regex, Timestamp};
use std::collections::HashSet;

const HOME: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER_HOME: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

impl ReceiverStore for Unanswered {
    fn read_sandbox(_row: &Document) -> Result<Sandbox, SandboxStoreError> {
        panic!("no Sandbox row was read")
    }

    fn persisted_status(kind: MajorOpKind) -> Result<SandboxStatus, SandboxStoreError> {
        assert_eq!(kind, MajorOpKind::ReviveSandbox);
        Ok(SandboxStatus::Reviving)
    }
}

fn receiver(boot: &str) -> RuntimeIdentity {
    RuntimeIdentity {
        sandbox_id: "sbx_lifecycle".into(),
        generation: 7,
        home_identity: HOME.into(),
        boot_id: boot.into(),
    }
}

fn owner(boot: &str, epoch: i64) -> Document {
    doc! {
        "protocol": 1_i64, "instance_id": "member-a", "epoch": epoch,
        "runtime": {
            "sandbox_id": "sbx_lifecycle", "generation": 7_i64,
            "home_identity": HOME, "boot_id": boot,
        },
    }
}

fn record(predecessor: Option<i64>, reserved: Option<i64>, binding: Bson) -> Document {
    doc! {
        "operation_id": "revive-a", "operation_fence": 1_i64, "phase": "executing",
        "member": "member-a", "revision": 4_i64, "runtime_id": "runtime-a",
        "generation": 7_i64, "home_identity": HOME,
        "predecessor_epoch": predecessor, "reserved_epoch": reserved, "binding": binding,
    }
}

fn row(epoch: Option<i64>, executing: Document) -> Document {
    let mut row = doc! { "_id": "sbx_lifecycle", EXECUTING: executing };
    if let Some(epoch) = epoch {
        row.insert("owner_epoch", epoch);
    }
    row
}

fn read(record: Document) -> ReceiverIncarnation {
    read_incarnation(&row(None, record), EXECUTING)
        .unwrap()
        .unwrap()
}

fn bound(boot: &str, epoch: i64) -> Bson {
    doc! { "owner": owner(boot, epoch), "watermark": Bson::Null }.into()
}

fn claim<'a>(home: &'a str, bound: Option<BoundBoot<'a, u8>>) -> ReceiverClaim<'a, u8> {
    ReceiverClaim {
        operation_id: "revive-a",
        operation_fence: 1,
        phase: OpExecPhase::Executing,
        member: "member-a",
        revision: 4,
        runtime_id: "runtime-a",
        generation: 7,
        home_identity: home,
        predecessor_epoch: Some(3),
        reserved_epoch: Some(4),
        bound,
    }
}

fn runtime(generation: u64) -> ReceiverRuntime<'static> {
    ReceiverRuntime {
        sandbox_id: "sbx_lifecycle",
        generation,
        home_identity: HOME,
        boot_id: "boot-a",
    }
}

#[test]
fn a_leg_is_its_operation_fence_phase_and_member() {
    let held = claim(HOME, None);
    assert!(same_receiver_leg(&held, &claim(OTHER_HOME, None)));
    for change in [
        |claim: &mut ReceiverClaim<'_, u8>| claim.operation_id = "revive-b",
        |claim: &mut ReceiverClaim<'_, u8>| claim.operation_fence = 2,
        |claim: &mut ReceiverClaim<'_, u8>| claim.phase = OpExecPhase::FencingRollback,
        |claim: &mut ReceiverClaim<'_, u8>| claim.member = "member-b",
    ] {
        let mut other = claim(HOME, None);
        change(&mut other);
        assert!(!same_receiver_leg(&held, &other));
    }
}

#[test]
fn a_reservation_names_one_runtime_and_home() {
    let held = claim(HOME, None);
    let mut same = claim(HOME, None);
    same.operation_fence = 9;
    assert!(same_reserved_runtime(&held, &same));
    for change in [
        |claim: &mut ReceiverClaim<'_, u8>| claim.revision = 5,
        |claim: &mut ReceiverClaim<'_, u8>| claim.runtime_id = "runtime-b",
        |claim: &mut ReceiverClaim<'_, u8>| claim.generation = 8,
        |claim: &mut ReceiverClaim<'_, u8>| claim.home_identity = OTHER_HOME,
    ] {
        let mut other = claim(HOME, None);
        change(&mut other);
        assert!(!same_reserved_runtime(&held, &other));
    }
}

#[test]
fn each_stored_record_allows_one_step() {
    let open = read(record(Some(3), Some(4), Bson::Null));
    let settled = read(record(Some(3), Some(4), bound("boot-a", 4)));
    let mut settled_row = row(Some(4), Document::new());
    settled_row.insert(CURRENT_OWNER, owner("boot-a", 4));
    let boot = receiver("boot-a");
    let other_boot = receiver("boot-b");
    let step = |row: &Document, held, proposed, boot, expected, current| match staged_step(
        row, held, proposed, boot, expected, current,
    )
    .unwrap()
    {
        ReceiverStep::Superseded => "superseded",
        ReceiverStep::Replay(record) => {
            assert_eq!(Some(record), held);
            "replay"
        }
        ReceiverStep::Reserve => "reserve",
        ReceiverStep::Bind((receiver, watermark)) => {
            assert_eq!((receiver.boot_id.as_str(), watermark), ("boot-a", None));
            "bind"
        }
    };
    let empty = Document::new();
    let bind = Some((&boot, None));

    // No record of this leg: only the expected epoch reserves, and nothing binds.
    assert_eq!(step(&empty, None, &open, None, Some(3), Some(3)), "reserve");
    assert_eq!(
        step(&empty, None, &open, None, Some(3), Some(4)),
        "superseded"
    );
    assert_eq!(
        step(&empty, None, &open, bind, Some(3), Some(3)),
        "superseded"
    );
    let mut earlier = record(Some(3), Some(4), Bson::Null);
    earlier.insert("operation_id", "revive-0");
    let earlier = read(earlier);
    assert_eq!(
        step(&empty, Some(&earlier), &open, None, Some(3), Some(3)),
        "reserve"
    );

    // The open reservation replays a reserve and binds once.
    assert_eq!(
        step(&empty, Some(&open), &open, None, Some(9), Some(3)),
        "replay"
    );
    assert_eq!(
        step(&empty, Some(&open), &open, bind, Some(3), Some(3)),
        "bind"
    );
    assert_eq!(
        step(&empty, Some(&open), &open, bind, Some(9), Some(3)),
        "superseded"
    );
    assert_eq!(
        step(&empty, Some(&open), &open, bind, Some(4), Some(4)),
        "superseded"
    );
    let floor = read(record(Some(3), Some(5), Bson::Null));
    assert_eq!(
        step(&empty, Some(&floor), &open, bind, Some(3), Some(3)),
        "superseded"
    );
    assert_eq!(
        step(&empty, Some(&open), &settled, bind, Some(3), Some(3)),
        "superseded"
    );
    let mut moved = record(Some(3), Some(4), Bson::Null);
    moved.insert("runtime_id", "runtime-b");
    let moved = read(moved);
    assert_eq!(
        step(&empty, Some(&moved), &open, None, Some(3), Some(3)),
        "superseded"
    );

    // The bound record replays only its own boot under its own stored owner.
    for expected in [Some(3), Some(4)] {
        for boot in [None, bind] {
            assert_eq!(
                step(&settled_row, Some(&settled), &open, boot, expected, Some(4)),
                "replay"
            );
        }
    }
    let foreign = Some((&other_boot, None));
    assert_eq!(
        step(
            &settled_row,
            Some(&settled),
            &open,
            foreign,
            Some(4),
            Some(4)
        ),
        "superseded"
    );
    assert_eq!(
        step(&settled_row, Some(&settled), &open, bind, Some(9), Some(4)),
        "superseded"
    );
    assert_eq!(
        step(&settled_row, Some(&settled), &open, bind, Some(3), Some(5)),
        "superseded"
    );
    assert_eq!(
        step(&empty, Some(&settled), &open, bind, Some(3), Some(4)),
        "superseded"
    );
}

#[test]
fn the_other_leg_keeps_its_own_field() {
    assert_eq!(other_incarnation_field(OpExecPhase::Executing), ROLLBACK);
    assert_eq!(
        other_incarnation_field(OpExecPhase::FencingRollback),
        EXECUTING
    );
}

#[test]
fn a_reservation_is_above_every_epoch_of_its_home() {
    let at = |home_identity, highest| {
        Some(HomeEpoch {
            home_identity,
            highest,
        })
    };
    assert_eq!(next_reserved_epoch(None, None, HOME, None), Ok(None));
    assert_eq!(next_reserved_epoch(None, None, HOME, Some(3)), Ok(Some(4)));
    assert_eq!(
        next_reserved_epoch(at(HOME, Some(9)), at(HOME, Some(12)), HOME, Some(3)),
        Ok(Some(13))
    );
    assert_eq!(
        next_reserved_epoch(at(OTHER_HOME, Some(9)), at(HOME, None), HOME, Some(3)),
        Ok(Some(4))
    );
    assert_eq!(
        next_reserved_epoch(at(HOME, Some(i64::MAX)), None, HOME, Some(3)),
        Err(EpochExhausted)
    );
}

#[test]
fn a_context_without_an_owner_expects_no_epoch() {
    assert_eq!(expected_receiver_epoch(0), Ok(None));
    assert_eq!(expected_receiver_epoch(3), Ok(Some(3)));
    assert_eq!(expected_receiver_epoch(1 << 63), Err(EpochOutOfRange));
}

#[test]
fn only_an_image_rollback_reserves_the_next_generation() {
    use MajorOpKind::{ReviveSandbox, UpdateSandboxImage};
    use OpExecPhase::{Executing, FencingRollback};
    assert_eq!(reserved_generation(ReviveSandbox, Executing, 7), Some(7));
    assert_eq!(
        reserved_generation(UpdateSandboxImage, Executing, 7),
        Some(7)
    );
    assert_eq!(
        reserved_generation(UpdateSandboxImage, FencingRollback, 7),
        Some(8)
    );
    assert_eq!(reserved_generation(ReviveSandbox, FencingRollback, 7), None);
    assert_eq!(
        reserved_generation(UpdateSandboxImage, FencingRollback, u64::MAX),
        None
    );
}

#[test]
fn a_reservation_names_the_held_operation() {
    let ctx = revive();
    let proposed = read(record(None, None, Bson::Null));
    let guard = incarnation_guard("reviving", &ctx, &proposed).unwrap();
    assert_eq!(guard.get_i64("revision").ok(), Some(4));
    assert!(!guard.contains_key("owner_epoch"));
    let clauses = guard
        .get_document("$expr")
        .unwrap()
        .get_array("$and")
        .unwrap();
    assert!(!clauses.is_empty());
    assert!(clauses
        .iter()
        .all(|clause| !clause.to_string().contains("$owner_epoch")));
    let phase = operation_phase_filter("reviving", &ctx, ctx.lease.phase, true).unwrap();
    let held = phase
        .get_document("$expr")
        .unwrap()
        .get_array("$and")
        .unwrap();
    let (epoch, kept): (Vec<_>, Vec<_>) = held
        .iter()
        .partition(|clause| clause.to_string().contains("$owner_epoch"));
    assert_eq!(epoch.len(), 1);
    assert_eq!(clauses.iter().collect::<Vec<_>>(), kept);

    let mut agent = ctx.clone();
    agent.resource = OperationResource::Agent("agent-a".into());
    let mut workspace = ctx.clone();
    workspace.resource = OperationResource::Workspace("ws-a".into());
    let mut fence = ctx.clone();
    fence.lease.op_fence = 2;
    let mut phase = ctx.clone();
    phase.lease.phase = OpExecPhase::FencingRollback;
    let mut generation = ctx.clone();
    generation.runtime_generation = 8;
    for refused in [&agent, &workspace, &fence, &phase, &generation] {
        assert_eq!(
            incarnation_guard("reviving", refused, &proposed),
            Err(SandboxStoreError::Conflict)
        );
    }
    let mut homeless = record(None, None, Bson::Null);
    homeless.insert("home_identity", "home-a");
    assert_eq!(
        incarnation_guard("reviving", &ctx, &read(homeless)),
        Err(SandboxStoreError::Conflict)
    );

    let operation = ReceiverOperation {
        resource: &ctx.resource,
        operation_id: "revive-a",
        owner_member: "member-a",
        fence: 1,
        kind: MajorOpKind::ReviveSandbox,
        phase: OpExecPhase::Executing,
        runtime_generation: 7,
    };
    let mut unnamed = claim(HOME, None);
    unnamed.runtime_id = "";
    assert!(reservation_admitted(
        &operation,
        &claim(HOME, None),
        |home| home == HOME
    ));
    assert!(!reservation_admitted(&operation, &unnamed, |_| panic!(
        "the Home is judged last"
    )));
}

#[test]
fn a_boot_of_another_sandbox_or_runtime_is_refused() {
    assert!(boot_matches_reservation(
        "sbx-a",
        "runtime-a",
        "sbx-a",
        "runtime-a"
    ));
    assert!(!boot_matches_reservation(
        "sbx-a",
        "runtime-a",
        "sbx-b",
        "runtime-a"
    ));
    assert!(!boot_matches_reservation(
        "sbx-a",
        "runtime-a",
        "sbx-a",
        "runtime-b"
    ));
}

#[test]
fn a_verified_boot_gets_the_next_owner_epoch() {
    let present =
        |retired, epoch| move || Ok::<_, ()>(ReceiverWatermark::Present { retired, epoch });
    let reserved = claim(HOME, None);
    let mut first = claim(HOME, None);
    first.predecessor_epoch = None;
    first.reserved_epoch = None;
    assert_eq!(
        receiver_owner_epoch(&reserved, &runtime(7), present(true, 9)),
        Ok(10)
    );
    assert_eq!(
        receiver_owner_epoch(&reserved, &runtime(7), present(false, 1)),
        Ok(4)
    );
    assert_eq!(
        receiver_owner_epoch(&first, &runtime(7), || Ok::<_, ()>(
            ReceiverWatermark::Absent
        )),
        Ok(1)
    );
    for (observed, refusal) in [
        (present(true, 9), OwnerEpochRefusal::Retired),
        (present(false, u64::MAX), OwnerEpochRefusal::OutOfRange),
        (
            present(false, i64::MAX as u64),
            OwnerEpochRefusal::Exhausted,
        ),
    ] {
        assert_eq!(
            receiver_owner_epoch(&first, &runtime(7), observed),
            Err(refusal)
        );
    }
    assert_eq!(
        receiver_owner_epoch(&first, &runtime(7), || Ok::<_, ()>(
            ReceiverWatermark::Unobserved
        )),
        Err(OwnerEpochRefusal::Missing)
    );
    assert_eq!(
        receiver_owner_epoch(&first, &runtime(7), || Err("unread")),
        Err(OwnerEpochRefusal::Watermark("unread"))
    );
    assert_eq!(
        receiver_owner_epoch::<_, ()>(&first, &runtime(8), || panic!("another receiver")),
        Err(OwnerEpochRefusal::OtherReceiver)
    );
}

/// A row with an owner always reserves a floor, so an unread watermark cannot
/// start its epochs again.
#[test]
fn a_reservation_over_an_owner_never_starts_again() {
    let reserved = next_reserved_epoch(None, None, HOME, Some(9)).unwrap();
    assert_eq!(reserved, Some(10));
    let mut over_owner = claim(HOME, None);
    over_owner.predecessor_epoch = Some(9);
    over_owner.reserved_epoch = reserved;
    assert_eq!(
        receiver_owner_epoch(&over_owner, &runtime(7), || Ok::<_, ()>(
            ReceiverWatermark::Unobserved
        )),
        Ok(10)
    );
}

#[test]
fn a_selected_owner_keeps_each_refusal() {
    let watermarked = |watermark: Document| {
        let mut stored = record(None, None, Bson::Null);
        stored.insert(
            "binding",
            doc! { "owner": owner("boot-a", 4), "watermark": watermark },
        );
        read_incarnation(&row(None, stored), EXECUTING).map(|record| record.is_some())
    };
    let seen = |state: Document| {
        let mut runtime = owner("boot-a", 1).get_document("runtime").unwrap().clone();
        runtime.insert("boot_id", "boot-a");
        doc! { "receiver": runtime, "record": state }
    };
    let present = |retired: bool, epoch: i64| {
        seen(doc! { "state": "present", "owner": owner("boot-0", epoch), "retired": retired })
    };
    assert_eq!(watermarked(present(false, 3)), Ok(true));
    assert_eq!(
        watermarked(present(true, 3)),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        watermarked(present(false, i64::MAX)),
        Err(SandboxStoreError::Corrupt(
            "Home owner epoch is exhausted".into()
        ))
    );
    // The stored owner is not the one that this watermark selects.
    assert_eq!(
        watermarked(seen(doc! { "state": "absent" })),
        Err(SandboxStoreError::Corrupt(
            "invalid Sandbox receiver incarnation binding".into()
        ))
    );
    let mut foreign = present(false, 3);
    foreign
        .get_document_mut("receiver")
        .unwrap()
        .insert("boot_id", "boot-b");
    assert!(
        matches!(watermarked(foreign), Err(SandboxStoreError::Corrupt(text))
        if text.contains("names another receiver or Home"))
    );
    assert_eq!(
        read_incarnation(
            &row(None, record(None, None, bound("boot-a", 4))),
            EXECUTING
        ),
        Err(SandboxStoreError::Unavailable(
            "missing authenticated Sandbox ownership watermark".into()
        ))
    );
}

#[test]
fn a_written_record_is_read_back_with_its_owner() {
    assert_eq!(
        receiver_receipt(Some(4), Some(3)),
        ReceiverReceipt::Bound(4)
    );
    assert_eq!(
        receiver_receipt(None::<u8>, None),
        ReceiverReceipt::Reserved(None)
    );
    let guard = doc! { "_id": "sbx_lifecycle" };
    let settled = record(Some(3), Some(4), bound("boot-a", 4));
    assert_eq!(
        incarnation_receipt(&guard, EXECUTING, &read(settled.clone())),
        Ok(doc! {
            "_id": "sbx_lifecycle", EXECUTING: settled,
            "owner_epoch": 4_i64, CURRENT_OWNER: owner("boot-a", 4),
        })
    );
    for predecessor in [None, Some(3)] {
        let open = record(predecessor, Some(4), Bson::Null);
        assert_eq!(
            incarnation_receipt(&guard, ROLLBACK, &read(open.clone())),
            Ok(doc! { "_id": "sbx_lifecycle", ROLLBACK: open, "owner_epoch": predecessor })
        );
    }
}

#[test]
fn a_binding_of_another_row_is_refused() {
    assert_eq!(bound_row_matches(Some("a"), || Ok::<_, ()>("a")), Ok(true));
    assert_eq!(bound_row_matches(Some("a"), || Ok::<_, ()>("b")), Ok(false));
    assert_eq!(
        bound_row_matches(Some("a"), || Err("unread")),
        Err("unread")
    );
    assert_eq!(
        bound_row_matches::<()>(None, || panic!("no owner was selected")),
        Ok(false)
    );
    let mut foreign = row(None, record(Some(3), Some(4), bound("boot-a", 4)));
    assert!(read_incarnation(&foreign, EXECUTING)
        .unwrap()
        .unwrap()
        .is_bound());
    foreign.insert("_id", "sbx_other");
    assert_eq!(
        read_incarnation(&foreign, EXECUTING),
        Err(SandboxStoreError::Corrupt(
            "invalid Sandbox receiver incarnation binding".into()
        ))
    );
}

#[test]
fn only_a_confirmed_write_returns_its_record() {
    assert_eq!(confirmed_record(Confirmed::Applied(4)), Some(4));
    assert_eq!(confirmed_record(Confirmed::Replayed(4)), Some(4));
    assert_eq!(confirmed_record(Confirmed::<u8>::StaleFence), None);
    assert_eq!(confirmed_record(Confirmed::<u8>::Superseded), None);
}

#[test]
fn every_guarded_field_keeps_its_stored_value() {
    assert_eq!(field_guard(Some(4)), FieldGuard::Exact(4));
    assert_eq!(field_guard(None::<u8>), FieldGuard::Absent);
    let row = doc! { "owner_epoch": Bson::Null };
    assert_eq!(
        exact_field(&row, "owner_epoch"),
        doc! { "$expr": { "$eq": ["$owner_epoch", { "$literal": Bson::Null }] } }
    );
    assert_eq!(
        exact_field(&row, EXECUTING),
        doc! { EXECUTING: { "$exists": false } }
    );
}

#[test]
fn a_stored_epoch_is_a_positive_integer_or_absent() {
    for absent in [doc! {}, doc! { "owner_epoch": Bson::Null }] {
        assert_eq!(read_epoch(&absent), Ok(None));
    }
    assert_eq!(read_epoch(&doc! { "owner_epoch": 3_i32 }), Ok(Some(3)));
    assert_eq!(
        read_epoch(&doc! { "owner_epoch": 1_i64 << 40 }),
        Ok(Some(1 << 40))
    );
    for invalid in [
        Bson::Int32(0),
        Bson::Int64(-1),
        Bson::Double(3.0),
        Bson::String("3".into()),
    ] {
        assert_eq!(
            read_epoch(&doc! { "owner_epoch": invalid }),
            Err(SandboxStoreError::Corrupt(
                "invalid BSON Sandbox owner epoch".into()
            ))
        );
    }
}

#[test]
fn a_record_is_viewed_with_every_deciding_field() {
    let decoders = Unanswered::READBACK;
    let open = read(record(Some(3), Some(4), Bson::Null));
    let settled = read(record(Some(3), Some(4), bound("boot-a", 4)));
    let view = (decoders.record)(&settled);
    assert_eq!(
        (
            view.operation_id,
            view.operation_fence,
            view.phase,
            view.member,
            view.runtime_id
        ),
        (
            "revive-a",
            1,
            OpExecPhase::Executing,
            "member-a",
            "runtime-a"
        )
    );
    assert_eq!(view.owner.map(|owner| owner.epoch), Some(4));
    assert!((decoders.record)(&open).owner.is_none());
    assert_eq!((open.is_bound(), settled.is_bound()), (false, true));
    assert_eq!((decoders.highest_epoch)(&open), Some(4));
    // A takeover passes the reservations of both legs.
    let mut both = row(Some(4), record(Some(3), Some(4), bound("boot-a", 4)));
    let mut rollback = record(Some(8), Some(9), Bson::Null);
    rollback.insert("phase", "fencing_rollback");
    both.insert(ROLLBACK, rollback);
    assert_eq!(epoch_after_reservations(&both, 5, &decoders), Ok(10));
    // A different value in any deciding field is another record.
    for (field, value) in [
        ("operation_id", Bson::from("revive-b")),
        ("operation_fence", Bson::Int64(2)),
        ("phase", Bson::from("fencing_rollback")),
        ("member", Bson::from("member-b")),
        ("revision", Bson::Int64(5)),
        ("runtime_id", Bson::from("runtime-b")),
        ("generation", Bson::Int64(8)),
        ("home_identity", Bson::from(OTHER_HOME)),
        ("predecessor_epoch", Bson::Int64(2)),
        ("reserved_epoch", Bson::Int64(5)),
    ] {
        let mut other = record(Some(3), Some(4), Bson::Null);
        other.insert(field, value);
        let boot = receiver("boot-a");
        let step = staged_step(
            &Document::new(),
            Some(&open),
            &read(other),
            Some((&boot, None)),
            Some(3),
            Some(3),
        );
        assert!(matches!(step, Ok(ReceiverStep::Superseded)), "{field}");
    }
}

#[tokio::test]
async fn a_refused_reservation_reads_no_row() {
    let store = Unanswered::new(None).await;
    let target = |runtime_id| ReceiverIncarnationTarget {
        revision: 4,
        runtime_id,
        generation: 7,
        home_identity: HOME,
    };
    let ctx = revive();
    let refused = store
        .core()
        .reserve_receiver_incarnation(&store, &ctx, target(""));
    assert_eq!(refused.await, Err(SandboxStoreError::Conflict));
    assert!(store.measured().is_empty());
    // An admitted reservation starts its transaction and reaches the driver.
    let admitted = store
        .core()
        .reserve_receiver_incarnation(&store, &ctx, target("runtime-a"));
    assert!(matches!(
        admitted.await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert!(!store.measured().is_empty());

    let reservation = read(record(None, None, Bson::Null));
    let mut foreign = receiver("boot-a");
    foreign.sandbox_id = "sbx_other".into();
    for (runtime_id, boot) in [("runtime-a", &foreign), ("runtime-b", &receiver("boot-a"))] {
        let bound = store.core().bind_receiver_incarnation(
            &store,
            &ctx,
            &reservation,
            runtime_id,
            boot,
            None,
        );
        assert_eq!(bound.await, Err(SandboxStoreError::Conflict));
    }
}

fn watermark(retired: bool) -> SandboxOwnerWatermark {
    SandboxOwnerWatermark {
        receiver: receiver("boot-a"),
        record: SandboxOwnerRecord::Present {
            retired,
            owner: SandboxTransportOwner {
                protocol: OWNER_PROTOCOL_VERSION,
                runtime: receiver("boot-0"),
                instance_id: "member-0".into(),
                epoch: 3,
            },
        },
    }
}

#[test]
fn each_refused_owner_epoch_keeps_its_error() {
    let watermark = || SandboxStoreError::NotFound;
    for (refusal, error) in [
        (
            OwnerEpochRefusal::OtherReceiver,
            SandboxStoreError::Conflict,
        ),
        (OwnerEpochRefusal::Watermark(watermark()), watermark()),
        (OwnerEpochRefusal::Retired, SandboxStoreError::Conflict),
        (
            OwnerEpochRefusal::Missing,
            SandboxStoreError::Unavailable(
                "missing authenticated Sandbox ownership watermark".into(),
            ),
        ),
        (
            OwnerEpochRefusal::OutOfRange,
            SandboxStoreError::Corrupt("Home owner epoch exceeds the BSON integer range".into()),
        ),
        (
            OwnerEpochRefusal::Exhausted,
            SandboxStoreError::Corrupt("Home owner epoch is exhausted".into()),
        ),
    ] {
        assert_eq!(owner_epoch_error(refusal), error);
    }
}

#[test]
fn a_write_keeps_its_boot_and_watermark() {
    assert_eq!(IncarnationWrite::Reserve.owned().boot(), None);
    let receiver = receiver("boot-a");
    let (held, retired) = (watermark(false), watermark(true));
    for watermark in [None, Some(&held), Some(&retired)] {
        let write = IncarnationWrite::Bind(&receiver, watermark).owned();
        assert_eq!(write.boot(), Some((&receiver, watermark)));
        // Another attempt of the transaction borrows the same boot.
        assert_eq!(write.boot(), Some((&receiver, watermark)));
    }
}

/// A database pointer has no constructor, so it is read from its stored bytes.
pub(super) fn database_pointer() -> Bson {
    let mut bytes = vec![32, 0, 0, 0, 0x0c, b'p', 0, 8, 0, 0, 0];
    bytes.extend(b"db.rows\0");
    bytes.extend([3; 12]);
    bytes.push(0);
    let row = Document::from_reader(bytes.as_slice()).unwrap();
    row.get("p").unwrap().clone()
}

#[test]
fn every_stored_epoch_kind_is_named() {
    let named = |row: &Document| match owner_epoch_field(row) {
        ReceiverOwnerEpochField::Absent => ("absent", 0),
        ReceiverOwnerEpochField::Int32(value) => ("int32", i64::from(value)),
        ReceiverOwnerEpochField::Int64(value) => ("int64", value),
        ReceiverOwnerEpochField::Other => ("other", 0),
    };
    assert_eq!(named(&Document::new()), ("absent", 0));
    let kinds = [
        (Bson::Null, ("absent", 0)),
        (Bson::Int32(i32::MIN), ("int32", i64::from(i32::MIN))),
        (Bson::Int64(i64::MAX), ("int64", i64::MAX)),
        (Bson::Double(3.0), ("other", 0)),
        (Bson::String("3".into()), ("other", 0)),
        (Bson::Array(vec![Bson::Int64(3)]), ("other", 0)),
        (Bson::Document(doc! { "epoch": 3_i64 }), ("other", 0)),
        (Bson::Boolean(true), ("other", 0)),
        (
            Bson::RegularExpression(Regex {
                pattern: cstr!("3").into(),
                options: cstr!("").into(),
            }),
            ("other", 0),
        ),
        (Bson::JavaScriptCode("3".into()), ("other", 0)),
        (
            Bson::JavaScriptCodeWithScope(JavaScriptCodeWithScope {
                code: "3".into(),
                scope: Document::new(),
            }),
            ("other", 0),
        ),
        (
            Bson::Timestamp(Timestamp {
                time: 3,
                increment: 0,
            }),
            ("other", 0),
        ),
        (
            Bson::Binary(Binary {
                subtype: BinarySubtype::Generic,
                bytes: vec![3],
            }),
            ("other", 0),
        ),
        (Bson::ObjectId(ObjectId::from_bytes([3; 12])), ("other", 0)),
        (Bson::DateTime(bson::DateTime::from_millis(3)), ("other", 0)),
        (Bson::Symbol("3".into()), ("other", 0)),
        (Bson::Decimal128("3".parse().unwrap()), ("other", 0)),
        (Bson::Undefined, ("other", 0)),
        (Bson::MaxKey, ("other", 0)),
        (Bson::MinKey, ("other", 0)),
        (database_pointer(), ("other", 0)),
    ];
    let distinct: HashSet<_> = kinds
        .iter()
        .map(|(value, _)| std::mem::discriminant(value))
        .collect();
    assert_eq!(distinct.len(), 21);
    for (value, expected) in kinds {
        let text = format!("{value:?}");
        assert_eq!(named(&doc! { "owner_epoch": value }), expected, "{text}");
    }
    // The payload is named as stored. Only the rule after it asks for a positive one.
    for refused in [Bson::Int32(i32::MIN), Bson::Int64(0), Bson::Undefined] {
        assert_eq!(
            read_epoch(&doc! { "owner_epoch": refused }),
            Err(SandboxStoreError::Corrupt(
                "invalid BSON Sandbox owner epoch".into()
            ))
        );
    }
}
