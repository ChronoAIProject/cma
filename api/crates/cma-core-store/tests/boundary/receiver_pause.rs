//! The proof that a runtime stopped, with real rows, leases, digests and reads.
use super::{
    cold_receiver::native_home,
    legacy_receipts::sandbox,
    mongo_peer::{found, Peer},
};
use cma_core_store::{
    agent_receiver_pause::{
        committed_generation, committed_replacement, committed_revive_failure,
        pause_receipt_sha256, retain_revive_predecessor,
        retirement::{
            committed_retirement, paused_generation, receiver_replacement, receiver_stop,
            replacement,
        },
        rules::{pause_holder, replacement_holder, PauseHolder, ReplacementHolder},
        ReceiverReaders, RetireSeal, RetirementPause, RetirementReplacement, RevivePauseProof,
    },
    sandbox_transactions::{image_update_permits::ImageUpdateTarget, ApplyError},
};
use cma_operation_runner::fenced_timeout::QuiescenceTarget;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase, SandboxStatus},
    store::SandboxStoreError,
    RuntimeBinding, Sandbox, SandboxHome, SandboxHomeRecovery, SandboxSupersededHome,
};
use layer3_adapter::{
    owner_protocol::{ReceiverReplacement, ReceiverSettlementFailure},
    wire::v4::RuntimeIdentity,
};
use mongodb::bson::{
    deserialize_from_document, doc, serialize_to_bson, serialize_to_document, Bson, Document,
};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

const RUNTIME: &str = "runtime";
const NATIVE: &str = "agent-sandbox:member:sandbox-uid";
const TIME: &str = "2026-12-31T00:00:00Z";
/// The one Home of this Sandbox. Every new one gets its own volume.
static HOME: LazyLock<SandboxHome> =
    LazyLock::new(|| native_home(&layer2_core::SandboxId("sbx_receiver".into())));

const READERS: ReceiverReaders = ReceiverReaders {
    sandbox: read_sandbox,
    seal: read_seal,
    native_runtime,
};

fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
    let corrupt = |error: String| SandboxStoreError::Corrupt(error);
    let record = row
        .get_document("record")
        .map_err(|error| corrupt(error.to_string()))?;
    let mut parent: Sandbox =
        deserialize_from_document(record.clone()).map_err(|error| corrupt(error.to_string()))?;
    let lease = row.get_document("op_lease").ok();
    parent.hydrate_operation_lease(
        lease.map(|lease| deserialize_from_document(lease.clone()).expect("the lease is readable")),
    );
    Ok(parent)
}

fn read_seal(row: &Document, _: &Sandbox, lease: &ActiveOpLease) -> Option<RetireSeal> {
    let receipt = row
        .get_document("retirement_seal")
        .ok()?
        .get_document("receipt")
        .ok()?;
    let seal = RetireSeal {
        operation: receipt.get_str("op_id").ok()?.into(),
        fence: receipt.get_i64("op_fence").ok()?.try_into().ok()?,
    };
    (seal.operation == lease.op_id).then_some(seal)
}

fn native_runtime(home: &SandboxHome) -> Option<String> {
    let authority = home.receipt.as_ref()?.native_authority.as_ref()?;
    let name = authority.claim.sandbox_name.as_ref()?;
    Some(format!("agent-sandbox:{name}:{}", authority.sandbox_uid))
}

pub(super) fn lease(id: &str, kind: MajorOpKind, fence: u64) -> ActiveOpLease {
    let mut lease: ActiveOpLease = deserialize_from_document(doc! {
        "op_id": id, "op_kind": "pause_sandbox", "op_fence": 1_i64, "admitted_fence": 6_i64,
        "owner_member": "member", "lease_until_ms": 100_i64, "deadline_at_ms": 200_i64,
        "phase": "executing",
    })
    .unwrap();
    (lease.op_kind, lease.op_fence) = (kind, fence);
    lease
}

pub(super) fn binding(generation: u64, boot: &str, image: &str) -> RuntimeBinding {
    RuntimeBinding {
        runtime_id: RUNTIME.into(),
        runtime_version: image.into(),
        provision_generation: Some(generation),
        boot_id: Some(boot.into()),
        bound_at: TIME.into(),
    }
}

pub(super) fn digest(digit: &str) -> String {
    digit.repeat(64)
}

/// A stored Sandbox with the records of its last operation.
#[derive(Clone)]
pub(super) struct Case {
    pub(super) row: Document,
    pub(super) parent: Sandbox,
}

impl Case {
    pub(super) fn lease(&self) -> ActiveOpLease {
        self.parent.operation_lease().unwrap().clone()
    }

    fn change_lease(&mut self, change: fn(&mut ActiveOpLease)) {
        let mut lease = self.lease();
        change(&mut lease);
        self.parent.hydrate_operation_lease(Some(lease));
    }

    fn suspended(&mut self) -> &mut RuntimeBinding {
        self.parent
            .lifecycle
            .suspended_runtime
            .as_deref_mut()
            .unwrap()
    }

    fn successor(&mut self) -> &mut RuntimeBinding {
        self.parent.runtime.as_mut().unwrap()
    }

    fn recovery(&mut self) -> &mut SandboxHomeRecovery {
        self.parent.lifecycle.home_recovery.as_deref_mut().unwrap()
    }

    fn at(&mut self, key: &str) -> &mut Document {
        self.row.get_document_mut(key).unwrap()
    }

    fn generation(&self, runtime: &str) -> Option<u64> {
        committed_generation(&self.row, &self.parent, runtime, read_seal)
    }

    fn replaced(&self, captured: u64) -> Option<RuntimeIdentity> {
        let found = receiver_replacement(&self.row, &self.parent, RUNTIME, captured, read_seal);
        found.map(|replacement| match replacement {
            ReceiverReplacement::Revive(identity) => identity,
            ReceiverReplacement::ImageUpdate(identity) => identity,
        })
    }

    /// The same record under a retirement that keeps the operation before it.
    fn retire(mut self) -> Self {
        let retire = lease("retire", MajorOpKind::RetireSandbox, 10);
        let mut seal = doc! {"receipt": {"op_id": "retire", "op_fence": 10_i64}};
        if let Some(pause) = RetirementPause::capture(&self.row, &self.parent, &retire) {
            seal.insert("preceding_pause", serialize_to_document(&pause).unwrap());
        }
        if let Some(kept) = RetirementReplacement::capture(&self.row, &self.parent, &retire) {
            seal.insert(
                "preceding_replacement",
                serialize_to_document(&kept).unwrap(),
            );
        }
        self.row.insert("retirement_seal", seal);
        self.parent.status = SandboxStatus::Retiring;
        self.parent.hydrate_operation_lease(Some(retire));
        self
    }

    /// The row as the collection keeps it.
    pub(super) fn stored(&self) -> Document {
        let mut row = self.row.clone();
        row.insert("record", serialize_to_document(&self.parent).unwrap());
        row.insert("op_lease", serialize_to_document(&self.lease()).unwrap());
        row
    }
}

pub(super) fn identity(parent: &Sandbox) -> String {
    let home = parent.lifecycle.home.as_ref().unwrap();
    home.attachment().unwrap().identity().unwrap()
}

/// A Sandbox whose third start was paused.
pub(super) fn paused() -> Case {
    paused_at(3, "first")
}

/// A Sandbox that was paused on this start.
pub(super) fn paused_at(generation: u64, boot: &str) -> Case {
    let mut parent = sandbox("sbx_receiver");
    parent.status = SandboxStatus::Paused;
    parent.lifecycle.home = Some(Box::new(HOME.clone()));
    let home_identity = identity(&parent);
    parent.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: home_identity.clone(),
        source_generation: generation,
        resume_pause: None,
    }));
    let stopped = binding(generation, boot, "before");
    let target = QuiescenceTarget::RetainedRuntime {
        runtime_id: RUNTIME.into(),
        boot_id: boot.into(),
        home_identity: home_identity.clone(),
    };
    let row = doc! {
        "_id": parent.id.as_str(),
        "runtime_image": "before",
        "op_committed_phase": "executing",
        "op_quiescence_target": serialize_to_bson(&target).unwrap(),
        "op_pause_receipt_sha256": pause_receipt_sha256(&stopped, &home_identity).unwrap(),
        "op_terminal_result": {"op_fence": 8_i64, "sha256": digest("c")},
    };
    parent.lifecycle.suspended_runtime = Some(Box::new(stopped));
    parent.lifecycle.runtime_generation_high_water = generation;
    parent.hydrate_operation_lease(Some(lease("pause", MajorOpKind::PauseSandbox, 8)));
    Case { row, parent }
}

/// The same Sandbox after a Revive started it for the fourth time.
pub(super) fn revived() -> Case {
    revived_as(paused(), "second")
}

/// This paused Sandbox after a Revive gave it its next start.
pub(super) fn revived_as(paused: Case, boot: &str) -> Case {
    let Case {
        mut row,
        mut parent,
    } = paused;
    let generation = parent.lifecycle.runtime_generation_high_water + 1;
    let revive = lease("revive", MajorOpKind::ReviveSandbox, 9);
    retain_revive_predecessor(&mut row, &parent, &revive).unwrap();
    row.insert(
        "op_revive_dispatch",
        doc! {
            "runtime_id": RUNTIME, "boot_id": boot, "home_identity": identity(&parent),
            "payload_sha256": digest("d"),
        },
    );
    row.insert("op_revive_receipt_sha256", digest("e"));
    row.insert(
        "op_terminal_result",
        doc! {"op_fence": 9_i64, "sha256": digest("f")},
    );
    parent.status = SandboxStatus::Active;
    parent.lifecycle.suspended_runtime = None;
    parent.runtime = Some(binding(generation, boot, "before"));
    parent.lifecycle.runtime_generation_high_water = generation;
    parent.hydrate_operation_lease(Some(revive));
    Case { row, parent }
}

/// The same Sandbox after an image update started it for the fourth time.
pub(super) fn updated() -> Case {
    let Case { row, mut parent } = revived();
    let update = lease("update", MajorOpKind::UpdateSandboxImage, 9);
    let target = ImageUpdateTarget {
        request_id: "request".into(),
        operation_id: "update".into(),
        origin_fence: update.originating_fence(),
        target_image: "after".into(),
        original: binding(3, "first", "before"),
        generation: 4,
    };
    let origin = i64::try_from(target.origin_fence).unwrap();
    let row = doc! {
        "_id": row.get("_id").unwrap().clone(),
        "op_committed_phase": "executing",
        "op_terminal_result": {"op_fence": 9_i64, "sha256": digest("f")},
        "op_image_update_target": serialize_to_document(&target).unwrap(),
        "op_image_update_result": {
            "operation_id": "update", "request_id": "request", "origin_fence": origin,
            "write_fence": 9_i64, "generation": 4_i64, "runtime_id": RUNTIME, "boot_id": "second",
            "actual_image": "after", "target_image": "after", "original_image": "before",
            "rollback": false, "receipt_sha256": digest("e"),
        },
    };
    parent.runtime = Some(binding(4, "second", "after"));
    parent.hydrate_operation_lease(Some(update));
    Case { row, parent }
}

/// The paused Sandbox after a Revive of it was rolled back.
pub(super) fn failed_revive() -> Case {
    let mut case = paused();
    case.row.insert("op_committed_phase", "fencing_rollback");
    case.row.insert("op_rollback_cause", "deadline");
    case.row.insert("op_revive_rollback_sha256", digest("d"));
    case.row.insert(
        "op_terminal_result",
        doc! {"op_fence": 9_i64, "sha256": digest("e")},
    );
    let mut revive = lease("revive", MajorOpKind::ReviveSandbox, 9);
    revive.phase = OpExecPhase::FencingRollback;
    case.parent.hydrate_operation_lease(Some(revive));
    case
}

type Change = (&'static str, fn(&mut Case));

/// Both digits of a hexadecimal digest are read, and 63 of them are no digest.
const DIGESTS: [&str; 4] = ["", "g", "é", "short"];

fn damaged(kind: &str) -> String {
    match kind {
        "short" => "a".repeat(63),
        other => other.repeat(64 / other.len().max(1)),
    }
}

#[test]
fn a_pause_is_proved_by_its_receipt() {
    let case = paused();
    assert_eq!(case.generation(RUNTIME), Some(3));
    assert_eq!(case.generation("other"), None);
    let changes: [Change; 14] = [
        ("phase", |case| {
            case.row.insert("op_committed_phase", "fencing_rollback");
        }),
        ("running", |case| {
            case.parent.runtime = Some(binding(3, "first", "before"));
        }),
        ("no suspended binding", |case| {
            case.parent.lifecycle.suspended_runtime = None;
        }),
        ("runtime of the target", |case| {
            case.at("op_quiescence_target")
                .insert("runtime_id", "other");
        }),
        ("boot of the target", |case| {
            case.at("op_quiescence_target").insert("boot_id", "other");
        }),
        ("Home of the target", |case| {
            case.at("op_quiescence_target")
                .insert("home_identity", "other");
        }),
        ("kind of the target", |case| {
            let target = QuiescenceTarget::AgentSlot {
                runtime_id: RUNTIME.into(),
                boot_id: "first".into(),
                slot: "slot".into(),
                authority_fence: 8,
            };
            case.row
                .insert("op_quiescence_target", serialize_to_bson(&target).unwrap());
        }),
        ("receipt", |case| {
            case.row.insert("op_pause_receipt_sha256", digest("b"));
        }),
        ("image of the binding", |case| {
            case.suspended().runtime_version = "after".into();
        }),
        ("no end", |case| {
            case.row.remove("op_terminal_result");
        }),
        ("fence of the end", |case| {
            case.at("op_terminal_result").insert("op_fence", 7_i64);
        }),
        ("negative fence", |case| {
            case.at("op_terminal_result").insert("op_fence", -8_i64);
        }),
        ("kind of the lease", |case| {
            case.change_lease(|lease| lease.op_kind = MajorOpKind::RetireSandbox);
        }),
        ("phase of the lease", |case| {
            case.change_lease(|lease| lease.phase = OpExecPhase::FencingRollback);
        }),
    ];
    for (name, change) in changes {
        let mut case = paused();
        change(&mut case);
        assert_eq!(case.generation(RUNTIME), None, "{name}");
    }
    for kind in DIGESTS {
        let mut case = paused();
        case.at("op_terminal_result")
            .insert("sha256", damaged(kind));
        assert_eq!(case.generation(RUNTIME), None, "{kind}");
    }
    let mut case = paused();
    case.at("op_terminal_result").insert("op_fence", 8_i32);
    case.at("op_terminal_result").insert("sha256", digest("C"));
    assert_eq!(
        case.generation(RUNTIME),
        Some(3),
        "both number types and both cases are read"
    );

    let stopped = binding(3, "first", "before");
    let written = format!("[{},\"home\"]", serde_json::to_string(&stopped).unwrap());
    let expected = format!("{:x}", Sha256::digest(written));
    assert_eq!(pause_receipt_sha256(&stopped, "home").unwrap(), expected);
    assert_ne!(pause_receipt_sha256(&stopped, "other").unwrap(), expected);
}

fn successor(case: &Case, boot: &str) -> RuntimeIdentity {
    RuntimeIdentity {
        sandbox_id: case.parent.id.as_str().into(),
        generation: 4,
        home_identity: identity(&case.parent),
        boot_id: boot.into(),
    }
}

fn covers_the_earlier_starts(case: &Case) {
    let expected = successor(case, "second");
    let captured: Vec<_> = (0..=5).map(|captured| case.replaced(captured)).collect();
    let same = Some(expected);
    assert_eq!(
        captured,
        [None, same.clone(), same.clone(), same, None, None]
    );
    assert!(receiver_replacement(&case.row, &case.parent, "other", 2, read_seal).is_none());
}

fn refuses_each_change(case: fn() -> Case, changes: &[Change]) {
    for (name, change) in changes {
        let mut case = case();
        change(&mut case);
        assert_eq!(case.replaced(2), None, "{name}");
    }
}

/// The changes that no replacement survives.
const REPLACEMENT: [Change; 13] = [
    ("no successor", |case| case.parent.runtime = None),
    ("runtime of the successor", |case| {
        case.successor().runtime_id = "other".into()
    }),
    ("image of the successor", |case| {
        case.successor().runtime_version = "other".into()
    }),
    ("boot of the successor", |case| {
        case.successor().boot_id = Some("third".into())
    }),
    ("no boot", |case| case.successor().boot_id = None),
    ("start of the successor", |case| {
        case.successor().provision_generation = Some(5)
    }),
    ("no start", |case| {
        case.successor().provision_generation = None
    }),
    ("a later start", |case| {
        case.parent.lifecycle.runtime_generation_high_water = 5
    }),
    ("phase of the end", |case| {
        case.row.insert("op_committed_phase", "fencing_rollback");
    }),
    ("fence of the end", |case| {
        case.at("op_terminal_result").insert("op_fence", 8_i64);
    }),
    ("digest of the end", |case| {
        case.at("op_terminal_result").insert("sha256", damaged("g"));
    }),
    ("kind of the lease", |case| {
        case.change_lease(|lease| lease.op_kind = MajorOpKind::PauseSandbox);
    }),
    ("status", |case| {
        case.parent.status = SandboxStatus::Reviving
    }),
];

#[test]
fn a_revive_replaces_its_runtime_only_as_it_is_recorded() {
    let case = revived();
    let (original, found) = committed_replacement(&case.row, &case.parent, &case.lease()).unwrap();
    assert_eq!(original, binding(3, "first", "before"));
    assert!(
        matches!(found, ReceiverReplacement::Revive(found) if found == successor(&case, "second"))
    );
    covers_the_earlier_starts(&case);
    refuses_each_change(revived, &REPLACEMENT);
    refuses_each_change(
        revived,
        &[
            ("operation", |case| {
                case.at("op_revive_receiver_predecessor")
                    .insert("operation_id", "other");
            }),
            ("write fence", |case| {
                case.at("op_revive_receiver_predecessor")
                    .insert("write_fence", 8_i64);
            }),
            ("no predecessor", |case| {
                case.row.remove("op_revive_receiver_predecessor");
            }),
            ("unreadable binding", |case| {
                case.at("op_revive_receiver_predecessor")
                    .insert("binding", doc! {});
            }),
            ("same boot", |case| {
                let bound = serialize_to_document(&binding(3, "second", "before")).unwrap();
                case.at("op_revive_receiver_predecessor")
                    .insert("binding", bound);
            }),
            ("same start", |case| {
                let bound = serialize_to_document(&binding(4, "first", "before")).unwrap();
                case.at("op_revive_receiver_predecessor")
                    .insert("binding", bound);
            }),
            ("runtime of the dispatch", |case| {
                case.at("op_revive_dispatch").insert("runtime_id", "other");
            }),
            ("boot of the dispatch", |case| {
                case.at("op_revive_dispatch").insert("boot_id", "other");
            }),
            ("Home of the dispatch", |case| {
                case.at("op_revive_dispatch").remove("home_identity");
            }),
            ("payload", |case| {
                case.at("op_revive_dispatch")
                    .insert("payload_sha256", damaged("short"));
            }),
            ("receipt", |case| {
                case.row.remove("op_revive_receipt_sha256");
            }),
        ],
    );
    let mut fields = Document::new();
    let lease = case.lease();
    let refused = retain_revive_predecessor(&mut fields, &case.parent, &lease);
    assert!(matches!(
        refused,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    assert!(fields.is_empty());
    retain_revive_predecessor(&mut fields, &paused().parent, &lease).unwrap();
    let kept = serialize_to_document(&binding(3, "first", "before")).unwrap();
    let kept = doc! {"operation_id": "revive", "write_fence": 9_i64, "binding": kept};
    assert_eq!(fields, doc! {"op_revive_receiver_predecessor": kept});
}

#[test]
fn an_image_update_replaces_its_runtime_only_as_it_is_recorded() {
    let case = updated();
    let (original, found) = committed_replacement(&case.row, &case.parent, &case.lease()).unwrap();
    assert_eq!(original, binding(3, "first", "before"));
    let expected = successor(&case, "second");
    assert!(matches!(found, ReceiverReplacement::ImageUpdate(found) if found == expected));
    covers_the_earlier_starts(&case);
    refuses_each_change(updated, &REPLACEMENT);
    let changes: [(&str, &str, Bson); 18] = [
        ("op_image_update_target", "operation_id", "other".into()),
        ("op_image_update_target", "request_id", "other".into()),
        ("op_image_update_target", "origin_fence", 5_i64.into()),
        ("op_image_update_target", "generation", 5_i64.into()),
        ("op_image_update_target", "target_image", "other".into()),
        ("op_image_update_target", "unknown", true.into()),
        ("op_image_update_result", "operation_id", "other".into()),
        ("op_image_update_result", "request_id", "other".into()),
        ("op_image_update_result", "origin_fence", 5_i64.into()),
        ("op_image_update_result", "write_fence", 8_i64.into()),
        ("op_image_update_result", "generation", 3_i64.into()),
        ("op_image_update_result", "runtime_id", "other".into()),
        ("op_image_update_result", "boot_id", "first".into()),
        ("op_image_update_result", "actual_image", "before".into()),
        ("op_image_update_result", "target_image", "before".into()),
        ("op_image_update_result", "original_image", "after".into()),
        ("op_image_update_result", "rollback", true.into()),
        (
            "op_image_update_result",
            "receipt_sha256",
            damaged("é").into(),
        ),
    ];
    for (record, field, value) in changes {
        let mut case = updated();
        case.at(record).insert(field, value);
        assert_eq!(case.replaced(2), None, "{record}.{field}");
    }
    let mut case = updated();
    case.parent.lifecycle.home = None;
    assert_eq!(case.replaced(2), None, "the successor needs its Home");
}

#[test]
fn a_retirement_keeps_the_operation_before_it() {
    let case = paused().retire();
    assert_eq!(case.generation(RUNTIME), Some(3));
    let changes: [(&str, &str, Bson); 7] = [
        ("receipt", "op_id", "other".into()),
        ("receipt", "op_fence", 11_i64.into()),
        ("preceding_pause", "retire_op_id", "other".into()),
        ("preceding_pause", "retire_fence", 11_i64.into()),
        ("preceding_pause", "pause_op_id", "".into()),
        ("preceding_pause", "pause_op_id", "retire".into()),
        ("preceding_pause", "unknown", true.into()),
    ];
    for (record, field, value) in changes {
        let mut case = paused().retire();
        case.at("retirement_seal")
            .get_document_mut(record)
            .unwrap()
            .insert(field, value);
        assert_eq!(case.generation(RUNTIME), None, "{record}.{field}");
    }
    let ends: [(&str, Bson); 3] = [
        ("fence", 7_i64.into()),
        ("sha256", digest("d").into()),
        ("receipt_sha256", digest("d").into()),
    ];
    for (field, value) in ends {
        let mut case = paused().retire();
        let kept = case
            .at("retirement_seal")
            .get_document_mut("preceding_pause")
            .unwrap();
        kept.get_document_mut("terminal")
            .unwrap()
            .insert(field, value);
        assert_eq!(case.generation(RUNTIME), None, "terminal.{field}");
    }
    let mut late = paused().retire();
    late.at("op_terminal_result").insert("op_fence", 10_i64);
    let kept = late
        .at("retirement_seal")
        .get_document_mut("preceding_pause")
        .unwrap();
    kept.get_document_mut("terminal")
        .unwrap()
        .insert("fence", 10_i64);
    assert_eq!(
        late.generation(RUNTIME),
        None,
        "the Pause ended before the retirement"
    );

    for case in [revived, updated] {
        let sealed = case().retire();
        covers_the_earlier_starts(&sealed);
        assert_eq!(sealed.generation(RUNTIME), None);
        let changes: [(&str, Bson); 3] = [
            ("retire_op_id", "other".into()),
            ("retire_fence", 11_i64.into()),
            ("unknown", true.into()),
        ];
        for (field, value) in changes {
            let mut sealed = case().retire();
            let seal = sealed.at("retirement_seal");
            seal.get_document_mut("preceding_replacement")
                .unwrap()
                .insert(field, value);
            assert_eq!(sealed.replaced(2), None, "{field}");
        }
    }
    let retire = lease("retire", MajorOpKind::RetireSandbox, 10);
    let kept = RetirementReplacement::capture(&revived().row, &revived().parent, &retire).unwrap();
    assert_eq!(kept.predecessor, revived().lease());
    assert_eq!(
        (kept.retire_op_id.as_str(), kept.retire_fence),
        ("retire", 10)
    );
    let mut other = revived();
    other.parent.status = SandboxStatus::Paused;
    assert!(RetirementReplacement::capture(&other.row, &other.parent, &retire).is_none());
    let mut other = paused();
    other.parent.status = SandboxStatus::Active;
    assert!(RetirementPause::capture(&other.row, &other.parent, &retire).is_none());
    let failed = failed_revive();
    assert!(RetirementPause::capture(&failed.row, &failed.parent, &retire).is_none());
}

#[test]
fn a_revive_follows_only_the_pause_that_it_names() {
    let case = paused();
    let proof = RevivePauseProof::capture(&case.row, &case.parent).unwrap();
    assert_eq!(proof.operation_id, "pause");
    assert_eq!(proof.runtime.sandbox_id, case.parent.id);
    assert_eq!(
        (proof.runtime.generation, proof.runtime.boot_id.as_str()),
        (3, "first")
    );
    assert_eq!(proof.runtime.home_identity, identity(&case.parent));
    assert!(proof.ended(&case.lease(), &binding(3, "first", "before")));
    assert!(proof.matches_predecessor(&case.lease(), &case.parent));
    assert_eq!(
        proof.stop_binding(&case.parent),
        Some(&binding(3, "first", "before"))
    );
    let refusals: [Change; 8] = [
        ("status", |case| case.parent.status = SandboxStatus::Pausing),
        ("operation", |case| {
            case.change_lease(|lease| lease.op_kind = MajorOpKind::ReviveSandbox);
        }),
        ("fence", |case| {
            case.change_lease(|lease| lease.op_fence = 9)
        }),
        ("unnamed operation", |case| {
            case.change_lease(|lease| lease.op_id.clear())
        }),
        ("other Home", |case| {
            case.recovery().home_identity = "other".into()
        }),
        ("no Home", |case| case.parent.lifecycle.home_recovery = None),
        ("no start", |case| {
            let (mut stopped, home) = (binding(0, "first", "before"), identity(&case.parent));
            stopped.provision_generation = Some(0);
            let receipt = pause_receipt_sha256(&stopped, &home).unwrap();
            case.row.insert("op_pause_receipt_sha256", receipt);
            *case.suspended() = stopped;
        }),
        ("no boot", |case| {
            let (stopped, home) = (binding(3, "", "before"), identity(&case.parent));
            let receipt = pause_receipt_sha256(&stopped, &home).unwrap();
            case.row.insert("op_pause_receipt_sha256", receipt);
            case.at("op_quiescence_target").insert("boot_id", "");
            *case.suspended() = stopped;
        }),
    ];
    for (name, change) in refusals {
        let mut case = paused();
        change(&mut case);
        assert!(
            RevivePauseProof::capture(&case.row, &case.parent).is_none(),
            "{name}"
        );
    }
    let predecessors: [Change; 6] = [
        ("operation", |case| {
            case.change_lease(|lease| lease.op_id = "other".into())
        }),
        ("fence", |case| {
            case.change_lease(|lease| lease.op_fence = 9)
        }),
        ("Sandbox", |case| case.parent.id = sandbox("sbx_other").id),
        ("Home", |case| {
            case.recovery().home_identity = "other".into()
        }),
        ("binding", |case| {
            case.suspended().boot_id = Some("other".into())
        }),
        ("no binding", |case| {
            case.parent.lifecycle.suspended_runtime = None
        }),
    ];
    for (name, change) in predecessors {
        let mut case = paused();
        change(&mut case);
        assert!(
            !proof.matches_predecessor(&case.lease(), &case.parent),
            "{name}"
        );
    }

    let mut later = paused();
    *later.suspended() = binding(5, "third", "after");
    assert_eq!(
        proof.stop_binding(&later.parent),
        Some(&binding(3, "first", "before"))
    );
    later.suspended().runtime_id = "other".into();
    assert_eq!(
        proof.stop_binding(&later.parent),
        None,
        "another runtime was started"
    );
    *later.suspended() = binding(3, "third", "after");
    assert_eq!(
        proof.stop_binding(&later.parent),
        None,
        "the same start has another boot"
    );
    let mut stored = serialize_to_document(&proof).unwrap();
    assert_eq!(stored.remove("binding").is_some(), true);
    let bare: RevivePauseProof = deserialize_from_document(stored.clone()).unwrap();
    *later.suspended() = binding(5, "third", "after");
    assert_eq!(bare.stop_binding(&later.parent), None, "nothing was kept");
    assert!(!serialize_to_document(&bare)
        .unwrap()
        .contains_key("binding"));
    stored.insert("unknown", true);
    assert!(deserialize_from_document::<RevivePauseProof>(stored).is_err());

    let orders = [
        ("revive", 9, true),
        ("revive", 8, false),
        ("pause", 9, false),
        ("", 9, false),
    ];
    for (operation, fence, expected) in orders {
        assert_eq!(
            proof.precedes_revive(operation, fence),
            expected,
            "{operation} {fence}"
        );
    }
    let changes: [(&str, Bson); 3] = [
        ("fence", 0_i64.into()),
        ("sha256", damaged("short").into()),
        ("receipt_sha256", damaged("g").into()),
    ];
    for (field, value) in changes {
        let mut stored = serialize_to_document(&proof).unwrap();
        stored
            .get_document_mut("terminal")
            .unwrap()
            .insert(field, value);
        let changed: RevivePauseProof = deserialize_from_document(stored).unwrap();
        assert!(!changed.precedes_revive("revive", 9), "{field}");
    }
}

#[test]
fn a_failed_revive_stops_only_its_own_runtime() {
    let case = failed_revive();
    assert_eq!(case.generation(RUNTIME), Some(3));
    assert_eq!(case.generation("other"), None);
    for (cause, code) in [
        ("deadline", Some((9, "sandbox_revive_timeout"))),
        ("effect_refused", Some((9, "runtime_unavailable"))),
        ("other", None),
    ] {
        let mut case = failed_revive();
        case.row.insert("op_rollback_cause", cause);
        assert_eq!(
            committed_revive_failure(&case.parent, &case.row),
            code,
            "{cause}"
        );
        assert_eq!(case.generation(RUNTIME), code.map(|_| 3), "{cause}");
    }
    let changes: [Change; 9] = [
        ("status", |case| {
            case.parent.status = SandboxStatus::Reviving
        }),
        ("running", |case| {
            case.parent.runtime = Some(binding(4, "second", "before"))
        }),
        ("kind", |case| {
            case.change_lease(|lease| lease.op_kind = MajorOpKind::PauseSandbox)
        }),
        ("phase", |case| {
            case.change_lease(|lease| lease.phase = OpExecPhase::Executing)
        }),
        ("stored phase", |case| {
            case.row.insert("op_committed_phase", "executing");
        }),
        ("fence", |case| {
            case.at("op_terminal_result").insert("op_fence", 8_i64);
        }),
        ("no end", |case| {
            case.row.remove("op_terminal_result");
        }),
        ("digest", |case| {
            case.row.insert("op_revive_rollback_sha256", damaged("g"));
        }),
        ("no cause", |case| {
            case.row.remove("op_rollback_cause");
        }),
    ];
    for (name, change) in changes {
        let mut case = failed_revive();
        change(&mut case);
        assert_eq!(
            committed_revive_failure(&case.parent, &case.row),
            None,
            "{name}"
        );
        assert_eq!(case.generation(RUNTIME), None, "{name}");
    }
    let runtimes: [Change; 5] = [
        ("image", |case| {
            case.row.insert("runtime_image", "after");
        }),
        ("no image", |case| {
            case.row.remove("runtime_image");
        }),
        ("source of the Home", |case| {
            case.recovery().source_generation = 2
        }),
        ("later start", |case| {
            case.parent.lifecycle.runtime_generation_high_water = 2
        }),
        ("no start", |case| {
            case.suspended().provision_generation = Some(0);
            case.recovery().source_generation = 0;
        }),
    ];
    for (name, change) in runtimes {
        let mut case = failed_revive();
        change(&mut case);
        assert_eq!(case.generation(RUNTIME), None, "{name}");
    }
}

const STATUSES: [SandboxStatus; 9] = [
    SandboxStatus::Provisioning,
    SandboxStatus::Active,
    SandboxStatus::Pausing,
    SandboxStatus::Paused,
    SandboxStatus::Reviving,
    SandboxStatus::Rotating,
    SandboxStatus::Retiring,
    SandboxStatus::Failed,
    SandboxStatus::Retired,
];

#[test]
fn each_status_names_its_holder() {
    for status in STATUSES {
        let expected = match status {
            SandboxStatus::Active => Some(ReplacementHolder::Current),
            SandboxStatus::Retiring => Some(ReplacementHolder::Sealed),
            _ => None,
        };
        assert_eq!(replacement_holder(status), expected, "{status:?}");
        let pauses = [
            (MajorOpKind::PauseSandbox, PauseHolder::Current),
            (MajorOpKind::RetireSandbox, PauseHolder::Current),
            (MajorOpKind::ReviveSandbox, PauseHolder::FailedRevive),
        ];
        for (kind, paused) in pauses {
            let expected = match status {
                SandboxStatus::Paused => Some(paused),
                SandboxStatus::Retiring => Some(PauseHolder::Sealed),
                _ => None,
            };
            assert_eq!(pause_holder(status, kind), expected, "{status:?} {kind:?}");
        }
    }
}

fn superseded(home: SandboxHome) -> SandboxSupersededHome {
    SandboxSupersededHome {
        restore_id: "restore".into(),
        home: Box::new(home),
        home_identity: "earlier".into(),
        source_generation: 1,
        superseded_at: TIME.into(),
    }
}

fn retired(case: &Case, runtime: &str, captured: u64) -> bool {
    committed_retirement(&case.row, &case.parent, runtime, captured, &READERS)
}

#[test]
fn a_retirement_ends_only_the_runtimes_that_it_can_name() {
    let (running, stopped) = (revived().retire(), paused().retire());
    for case in [&running, &stopped] {
        let known = case.parent.lifecycle.runtime_generation_high_water;
        for captured in 0..=known + 1 {
            let covered = captured > 0 && captured <= known;
            assert_eq!(retired(case, RUNTIME, captured), covered, "{captured}");
            assert_eq!(retired(case, NATIVE, captured), covered, "{captured}");
            assert!(!retired(case, "other", captured), "{captured}");
        }
    }
    let changes: [Change; 4] = [
        ("status", |case| case.parent.status = SandboxStatus::Active),
        ("no lease", |case| case.parent.hydrate_operation_lease(None)),
        ("no seal", |case| {
            case.row.remove("retirement_seal");
        }),
        ("later start", |case| {
            case.parent.lifecycle.runtime_generation_high_water = 1
        }),
    ];
    for (name, change) in changes {
        let mut case = revived().retire();
        change(&mut case);
        assert!(!retired(&case, RUNTIME, 2), "{name}");
    }
    let mut ended = paused().retire();
    ended.parent.status = SandboxStatus::Retired;
    ended.parent.lifecycle.suspended_runtime = None;
    assert!(
        !retired(&ended, "other", 2),
        "its Home names the only runtime"
    );
    let home = ended.parent.lifecycle.home.take().unwrap();
    assert!(retired(&ended, "other", 2), "nothing is left to name one");
    ended.parent.lifecycle.superseded_homes = vec![superseded(*home)];
    assert!(
        retired(&ended, NATIVE, 2),
        "a replaced Home still names its runtime"
    );
    assert!(!retired(&ended, "other", 2));
    ended.parent.lifecycle.superseded_homes.clear();
    ended.parent.status = SandboxStatus::Retiring;
    assert!(!retired(&ended, "other", 2), "the retirement has not ended");
}

/// A peer that answers every read with these rows.
async fn holding(rows: Vec<Document>) -> Peer {
    Peer::start(move |command| found(command, rows.clone())).await
}

#[tokio::test]
async fn a_stop_reports_every_end_of_a_generation() {
    let mut ended = paused().retire();
    ended.parent.status = SandboxStatus::Retired;
    let identity = |case: &Case| Some(successor(case, "second"));
    let cases = [
        ("paused", paused(), Some(3), None, false),
        ("failed Revive", failed_revive(), Some(3), None, false),
        ("revived", revived(), None, identity(&revived()), false),
        ("updated", updated(), None, identity(&updated()), false),
        ("retired pause", paused().retire(), Some(3), None, true),
        (
            "retired revive",
            revived().retire(),
            None,
            identity(&revived()),
            true,
        ),
        ("retired", ended, None, None, true),
    ];
    for (name, case, pause, successor, retired) in cases {
        let peer = holding(vec![case.stored()]).await;
        let store = peer.store();
        let id = case.parent.id.as_str();
        let stop = receiver_stop(&store, &READERS, id, RUNTIME, 2)
            .await
            .unwrap();
        assert_eq!(
            (stop.paused_generation, stop.retired),
            (pause, retired),
            "{name}"
        );
        let named = stop.replacement.map(|replacement| match replacement {
            ReceiverReplacement::Revive(identity) => identity,
            ReceiverReplacement::ImageUpdate(identity) => identity,
        });
        assert_eq!(named, successor, "{name}");
        assert_eq!(peer.sent().len(), 1, "{name}");
        let later = receiver_stop(&store, &READERS, id, RUNTIME, 5)
            .await
            .unwrap();
        assert_eq!(later.paused_generation, None, "{name}");
        assert!(later.replacement.is_none() && !later.retired, "{name}");
    }
}

#[tokio::test]
async fn each_lookup_reads_its_own_rows_from_a_majority() {
    let replaced = [
        doc! {"op_revive_receiver_predecessor": {"$exists": true}},
        doc! {"op_image_update_result": {"$exists": true}},
    ];
    let filters = [
        doc! {"_id": "sbx", "status": {"$in": ["paused", "retiring"]}},
        doc! {
            "_id": "sbx", "status": {"$in": ["active", "retiring"]},
            "record.runtime.runtime_id": RUNTIME, "$or": replaced.clone(),
        },
        doc! {"_id": "sbx", "$or": [
            {"status": {"$in": ["paused", "retiring", "retired"]}},
            {"status": "active", "record.runtime.runtime_id": RUNTIME, "$or": replaced},
        ]},
    ];
    let peer = holding(vec![]).await;
    let store = peer.store();
    assert_eq!(
        paused_generation(&store, &READERS, "sbx", RUNTIME).await,
        Ok(None)
    );
    assert!(matches!(
        replacement(&store, &READERS, "sbx", RUNTIME, 2).await,
        Ok(None)
    ));
    let stop = receiver_stop(&store, &READERS, "sbx", RUNTIME, 2)
        .await
        .ok()
        .unwrap();
    assert!(stop.paused_generation.is_none() && stop.replacement.is_none() && !stop.retired);
    let sent = peer.sent();
    assert_eq!(sent.len(), filters.len());
    for (command, filter) in sent.iter().zip(filters) {
        assert_eq!(command.get_str("find").unwrap(), "sandboxes");
        assert_eq!(command.get_document("filter").unwrap(), &filter);
        let concern = command.get_document("readConcern").unwrap();
        assert_eq!(concern.get_str("level").unwrap(), "majority");
    }

    let (pause, revive) = (
        holding(vec![paused().stored()]).await,
        holding(vec![revived().stored()]).await,
    );
    let found = paused_generation(&pause.store(), &READERS, "sbx", RUNTIME).await;
    assert_eq!(found, Ok(Some(3)));
    let found = replacement(&revive.store(), &READERS, "sbx", RUNTIME, 2).await;
    let expected = successor(&revived(), "second");
    assert!(matches!(found, Ok(Some(ReceiverReplacement::Revive(found))) if found == expected));

    let updated_case = updated();
    let mut absent = revived().stored();
    absent.remove("op_revive_receiver_predecessor");
    let updated = holding(vec![updated_case.stored()]).await;
    let found = replacement(&updated.store(), &READERS, "sbx", RUNTIME, 2).await;
    let expected = successor(&updated_case, "second");
    assert!(
        matches!(found, Ok(Some(ReceiverReplacement::ImageUpdate(found))) if found == expected)
    );
    let without = holding(vec![absent]).await;
    assert!(matches!(
        replacement(&without.store(), &READERS, "sbx", RUNTIME, 2).await,
        Ok(None)
    ));

    let silent = Peer::start(|_| Some(doc! {"ok": 0, "code": 8000, "errmsg": "no answer"})).await;
    let damaged = holding(vec![doc! {"_id": "sbx"}]).await;
    let failures = [
        (silent, ReceiverSettlementFailure::Unavailable),
        (damaged, ReceiverSettlementFailure::Invalid),
    ];
    for (peer, failure) in failures {
        let store = peer.store();
        assert_eq!(
            paused_generation(&store, &READERS, "sbx", RUNTIME).await,
            Err(failure)
        );
        let found = replacement(&store, &READERS, "sbx", RUNTIME, 2).await;
        assert_eq!(found.err(), Some(failure));
        let found = receiver_stop(&store, &READERS, "sbx", RUNTIME, 2).await;
        assert_eq!(found.err(), Some(failure));
    }
}

#[test]
fn a_revive_follows_the_lease_and_the_binding_of_its_pause() {
    let case = paused();
    let proof = RevivePauseProof::capture(&case.row, &case.parent).unwrap();
    let (lease, stopped) = (case.lease(), binding(3, "first", "before"));
    assert!(proof.ended(&lease, &stopped));
    let leases: [(&str, fn(&mut ActiveOpLease)); 3] = [
        ("operation", |lease| lease.op_id = "other".into()),
        ("fence", |lease| lease.op_fence += 1),
        ("kind", |lease| lease.op_kind = MajorOpKind::ReviveSandbox),
    ];
    for (name, change) in leases {
        let mut lease = lease.clone();
        change(&mut lease);
        assert!(!proof.ended(&lease, &stopped), "{name}");
    }
    for (name, stopped) in [
        ("generation", binding(4, "first", "before")),
        ("boot", binding(3, "second", "before")),
        ("version", binding(3, "first", "after")),
    ] {
        assert!(!proof.ended(&lease, &stopped), "{name}");
    }
}
