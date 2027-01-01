use cma_core_store::{
    retirement_archive::{
        evidence::{ADMITTED, ORIGINAL},
        original::{
            accepted, archive_pending, binary, leased_fence, release_filter, retirement_fence,
            verify_original_seal, OriginalReaders,
        },
        original_rules::{archive_release_millis, archive_release_window},
        ExclusionReceipt, Request, REFUSED,
    },
    sandbox_storage::event_records::event_document,
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    OpExecPhase,
};
use layer2_core::sandbox::{
    retirement_archive::{RetirementArchiveReceipt, RetirementArchiveRequirement},
    store::SandboxStoreError,
    Sandbox, SandboxEvent, SandboxEventKind, SandboxHome, SandboxStatus,
};
use layer3_adapter::{permanent_custody::digest, HomeVolumePolicy, HomeVolumeReceipt};
use mongodb::bson::{
    deserialize_from_bson, doc, serialize_to_bson, serialize_to_vec, Bson, DateTime, Document,
};

const NOW: &str = "2026-01-01T00:00:00Z";
const LATER: &str = "2026-01-01T01:00:00Z";
const OPERATION: &str = "00000000-0000-4000-8000-000000000001";

pub(super) const READERS: OriginalReaders = OriginalReaders {
    sandbox: |row| {
        row.get("record")
            .cloned()
            .and_then(|record| deserialize_from_bson(record).ok())
            .ok_or_else(|| SandboxStoreError::Corrupt("record".into()))
    },
    origin_fence: |row, lease| {
        let stored = row.get_document("op_lease").ok()?.get("admitted_fence");
        match stored {
            None => Some(lease.op_fence),
            Some(stored) => stored.as_i64().and_then(|fence| u64::try_from(fence).ok()),
        }
    },
};

fn lease(operation: &str) -> ActiveOpLease {
    ActiveOpLease::successor(
        None,
        operation.into(),
        MajorOpKind::RetireSandbox,
        "manager".into(),
        1_767_225_600_000,
    )
    .unwrap()
}

fn row(sandbox: &Sandbox) -> Document {
    doc! {
        "_id": sandbox.id.as_str(),
        "owner": sandbox.owner.as_str(),
        "record": serialize_to_bson(sandbox).unwrap(),
    }
}

pub(super) struct Archived {
    pub request: Request,
    pub bytes: Vec<u8>,
    /// The row before its archive was admitted.
    source: Document,
    event: Document,
    pub row: Document,
}

/// A retiring Sandbox whose archive was admitted from a row with or without a lease.
pub(super) fn archived(leased: bool) -> Archived {
    let mut sandbox = super::legacy_receipts::sandbox("sbx_archive");
    sandbox.status = SandboxStatus::Retiring;
    sandbox.retired_at = None;
    sandbox.revision = 4;
    let mut home = SandboxHome::reserve(
        &sandbox.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture".into(),
            capacity_gib: 64,
            template_name: "seed".into(),
            template_generation: "generation".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "volume".into(),
        storage_generation: "generation".into(),
    })
    .unwrap();
    let home_identity = home.attachment().unwrap().identity().unwrap();
    sandbox.lifecycle.home = Some(Box::new(home));
    let mut source = row(&sandbox);
    if leased {
        source.insert("op_lease", serialize_to_bson(&lease("retire-one")).unwrap());
        source.insert("owner_slot_released", true);
    }
    let event = event_document(&SandboxEvent {
        sandbox_id: sandbox.id.clone(),
        seq: 1,
        appended_at: NOW.into(),
        kind: SandboxEventKind::StatusChanged {
            from: SandboxStatus::Active,
            to: SandboxStatus::Retiring,
        },
    })
    .unwrap();
    let request = Request {
        format: 1,
        operation_id: OPERATION.into(),
        sandbox_id: sandbox.id.0.clone(),
        expected_revision: sandbox.revision,
        source_sha256: digest(&serialize_to_vec(&source).unwrap()),
        retirement_intent_sha256: digest(&serialize_to_vec(&event).unwrap()),
        home_identity,
        cohort_sha256: "c".repeat(64),
        epoch: 1,
        roots: Vec::new(),
        exclusion_receipt: "/release/exclusion.json".into(),
        exclusion_sha256: "e".repeat(64),
    };
    let mut archived = Archived {
        bytes: Vec::new(),
        row: source.clone(),
        request,
        source,
        event,
    };
    archived.admit(sandbox);
    archived
}

impl Archived {
    /// Store the gate and the original again, as the admission does.
    fn admit(&mut self, mut sandbox: Sandbox) {
        self.bytes = serde_json::to_vec(&self.request).unwrap();
        sandbox.revision += 1;
        sandbox.lifecycle.retirement_archive = Some(RetirementArchiveRequirement {
            format: 1,
            operation_id: self.request.operation_id.clone(),
            plan_sha256: digest(&self.bytes),
            source_sha256: self.request.source_sha256.clone(),
            exclusion_sha256: self.request.exclusion_sha256.clone(),
            verified: None,
        });
        self.seal(&sandbox);
        self.row.insert(
            ORIGINAL,
            doc! {
                "request": binary(&self.bytes),
                "source": binary(&serialize_to_vec(&self.source).unwrap()),
                "intent": binary(&serialize_to_vec(&self.event).unwrap()),
            },
        );
    }

    fn seal(&mut self, sandbox: &Sandbox) {
        let record = serialize_to_bson(sandbox).unwrap();
        let bytes = serialize_to_vec(record.as_document().unwrap()).unwrap();
        self.row.insert(ADMITTED, digest(&bytes));
        self.row.insert("record", record);
    }

    pub fn sandbox(&self) -> Sandbox {
        (READERS.sandbox)(&self.row).unwrap()
    }

    fn accept(&self) -> Result<(), &'static str> {
        accepted(&self.row, &self.request, &self.bytes, READERS).map(drop)
    }

    fn sealed(&self) -> Result<(), &'static str> {
        verify_original_seal(&self.row, &self.request, READERS)
    }

    /// Change the source and bind the request to the new bytes.
    fn replace_source(&mut self, change: impl FnOnce(&mut Document)) {
        change(&mut self.source);
        self.request.source_sha256 = digest(&serialize_to_vec(&self.source).unwrap());
        let mut sandbox = (READERS.sandbox)(&self.row).unwrap();
        sandbox.revision -= 1;
        self.admit(sandbox);
    }
}

#[test]
fn an_archive_belongs_to_one_request() {
    let archived = archived(true);
    assert_eq!(archived.accept(), Ok(()));
    let changes: [fn(&mut Request); 4] = [
        |request| request.operation_id = "00000000-0000-4000-8000-000000000002".into(),
        |request| request.source_sha256 = "0".repeat(64),
        |request| request.exclusion_sha256 = "0".repeat(64),
        |request| request.sandbox_id = "sbx_other".into(),
    ];
    for change in changes {
        let mut request = archived.request.clone();
        change(&mut request);
        let answer = accepted(&archived.row, &request, &archived.bytes, READERS);
        assert_eq!(answer.map(drop), Err(REFUSED));
    }
    let mut spaced = archived.bytes.clone();
    spaced.push(b' ');
    assert_eq!(
        accepted(&archived.row, &archived.request, &spaced, READERS).map(drop),
        Err(REFUSED)
    );
    // The kept request must hold the same bytes, even when the gate names their digest.
    let mut changed = archived.row.clone();
    let original = changed.get_document_mut(ORIGINAL).unwrap();
    original.insert("request", binary(&spaced));
    assert_eq!(
        accepted(&changed, &archived.request, &archived.bytes, READERS).map(drop),
        Err(REFUSED)
    );
    for field in [ORIGINAL, "record"] {
        let mut missing = archived.row.clone();
        missing.remove(field);
        let answer = accepted(&missing, &archived.request, &archived.bytes, READERS);
        assert_eq!(answer.map(drop), Err(REFUSED), "{field}");
    }
}

#[test]
fn an_unfinished_archive_keeps_its_admitted_record() {
    let mut renamed = archived(true);
    let mut sandbox = renamed.sandbox();
    sandbox.name = "other".into();
    renamed
        .row
        .insert("record", serialize_to_bson(&sandbox).unwrap());
    assert_eq!(renamed.accept(), Err(REFUSED));
    // A new digest does not help a record at another revision.
    sandbox.revision += 1;
    renamed.seal(&sandbox);
    assert_eq!(renamed.accept(), Err(REFUSED));
    sandbox.revision -= 1;
    renamed.seal(&sandbox);
    assert_eq!(renamed.accept(), Ok(()));
    renamed.row.remove(ADMITTED);
    assert_eq!(renamed.accept(), Err(REFUSED));
    // A verified archive may advance to its end.
    sandbox.revision += 3;
    let gate = sandbox.lifecycle.retirement_archive.as_mut().unwrap();
    gate.verified = Some(RetirementArchiveReceipt {
        manifest_sha256: "1".repeat(64),
        custody_sha256: "2".repeat(64),
        verification_sha256: "3".repeat(64),
    });
    renamed
        .row
        .insert("record", serialize_to_bson(&sandbox).unwrap());
    assert_eq!(renamed.accept(), Ok(()));
}

#[test]
fn only_a_running_retirement_holds_the_fence() {
    let held = lease("retire-one");
    let stored = |lease: &ActiveOpLease, released: Bson| {
        doc! {
            "op_lease": serialize_to_bson(lease).unwrap(),
            "owner_slot_released": released,
        }
    };
    assert_eq!(
        retirement_fence(&stored(&held, Bson::Boolean(true))),
        Ok(held.op_fence)
    );
    for released in [
        Bson::Boolean(false),
        Bson::Null,
        Bson::String("true".into()),
    ] {
        assert_eq!(retirement_fence(&stored(&held, released)), Err(REFUSED));
    }
    let changes: [fn(&mut ActiveOpLease); 3] = [
        |lease| lease.op_kind = MajorOpKind::PauseSandbox,
        |lease| lease.phase = OpExecPhase::FencingRollback,
        |lease| lease.op_fence = 0,
    ];
    for change in changes {
        let mut other = held.clone();
        change(&mut other);
        assert_eq!(
            retirement_fence(&stored(&other, Bson::Boolean(true))),
            Err(REFUSED)
        );
    }
    let row = stored(&held, Bson::Boolean(true));
    assert_eq!(leased_fence(&row), Ok(Some(held.op_fence)));
    let row = stored(&held, Bson::Boolean(false));
    assert_eq!(leased_fence(&row), Err(REFUSED));
    assert_eq!(leased_fence(&doc! {}), Ok(None));
    assert_eq!(leased_fence(&doc! {"op_lease": Bson::Null}), Ok(None));
    for row in [
        doc! {"owner_slot_released": true},
        doc! {"op_lease": Bson::Null, "owner_slot_released": true},
        doc! {"op_lease": {"op_id": "retire-one"}, "owner_slot_released": true},
    ] {
        assert_eq!(retirement_fence(&row), Err(REFUSED));
    }
}

#[test]
fn the_source_is_that_of_the_sandbox_and_its_owner() {
    assert_eq!(archived(true).sealed(), Ok(()));
    let mut changed = archived(true);
    changed.source.insert("name", "other");
    let source = binary(&serialize_to_vec(&changed.source).unwrap());
    let original = changed.row.get_document_mut(ORIGINAL).unwrap();
    original.insert("source", source);
    assert_eq!(changed.sealed(), Err(REFUSED));
    let changes: [fn(&mut Document); 3] = [
        |source| drop(source.insert("_id", "sbx_other")),
        |source| drop(source.remove("_id")),
        |source| drop(source.insert("owner", "other")),
    ];
    for change in changes {
        let mut foreign = archived(true);
        foreign.replace_source(change);
        assert_eq!(foreign.accept(), Ok(()));
        assert_eq!(foreign.sealed(), Err(REFUSED));
    }
}

#[test]
fn a_leased_original_continues_under_its_first_fence() {
    let taken_over = |operation: &str, origin: i64| {
        let mut archived = archived(true);
        let mut next = lease(operation);
        next.op_fence = 9;
        let mut next = serialize_to_bson(&next).unwrap();
        next.as_document_mut()
            .unwrap()
            .insert("admitted_fence", origin);
        archived.row.insert("op_lease", next);
        archived.sealed()
    };
    let first = i64::try_from(lease("retire-one").op_fence).unwrap();
    assert_eq!(taken_over("retire-one", first), Ok(()));
    assert_eq!(taken_over("retire-one", first + 1), Err(REFUSED));
    assert_eq!(taken_over("retire-one", -1), Err(REFUSED));
    assert_eq!(taken_over("retire-two", first), Err(REFUSED));
    let mut unreleased = archived(true);
    unreleased.replace_source(|source| drop(source.insert("owner_slot_released", false)));
    assert_eq!(unreleased.sealed(), Err(REFUSED));
    let mut missing = archived(true);
    missing.row.remove("op_lease");
    assert_eq!(missing.sealed(), Err(REFUSED));
}

#[test]
fn an_original_without_a_lease_needs_its_exact_event() {
    assert_eq!(archived(false).sealed(), Ok(()));
    let mut empty = archived(false);
    empty.replace_source(|source| drop(source.insert("op_lease", Bson::Null)));
    assert_eq!(empty.sealed(), Ok(()));
    let changes: [fn(&mut Request); 3] = [
        |request| request.expected_revision += 1,
        |request| request.home_identity = "other".into(),
        |request| request.retirement_intent_sha256 = "0".repeat(64),
    ];
    for change in changes {
        let mut other = archived(false);
        change(&mut other.request);
        assert_eq!(other.sealed(), Err(REFUSED));
    }
    let event = |sandbox: &str, to: SandboxStatus| {
        let mut archived = archived(false);
        let mut event = SandboxEvent {
            sandbox_id: archived.sandbox().id,
            seq: 1,
            appended_at: NOW.into(),
            kind: SandboxEventKind::StatusChanged {
                from: SandboxStatus::Active,
                to,
            },
        };
        event.sandbox_id.0 = sandbox.into();
        let bytes = serialize_to_vec(&event_document(&event).unwrap()).unwrap();
        archived.request.retirement_intent_sha256 = digest(&bytes);
        let original = archived.row.get_document_mut(ORIGINAL).unwrap();
        original.insert("intent", binary(&bytes));
        archived.sealed()
    };
    assert_eq!(event("sbx_archive", SandboxStatus::Retiring), Ok(()));
    assert_eq!(event("sbx_archive", SandboxStatus::Failed), Err(REFUSED));
    assert_eq!(event("sbx_other", SandboxStatus::Retiring), Err(REFUSED));
}

#[test]
fn an_archive_waits_until_its_receipt_is_kept() {
    let mut archived = archived(true);
    assert_eq!(archive_pending(&archived.row, READERS), Ok(true));
    assert_eq!(
        archive_pending(
            &doc! {"record": {"lifecycle": {"retirement_archive": Bson::Null}}},
            READERS
        ),
        Ok(false)
    );
    // A receipt without its kept evidence never releases the Sandbox.
    let mut sandbox = archived.sandbox();
    let gate = sandbox.lifecycle.retirement_archive.as_mut().unwrap();
    gate.verified = Some(RetirementArchiveReceipt {
        manifest_sha256: "1".repeat(64),
        custody_sha256: "2".repeat(64),
        verification_sha256: "3".repeat(64),
    });
    archived
        .row
        .insert("record", serialize_to_bson(&sandbox).unwrap());
    assert_eq!(archived.accept(), Ok(()));
    assert_eq!(archived.sealed(), Ok(()));
    assert_eq!(archive_pending(&archived.row, READERS), Err(REFUSED));
}

fn authority(qualified_at: &str, expires_at: &str) -> ExclusionReceipt {
    let hash = || "a".repeat(64);
    ExclusionReceipt {
        format: 1,
        operation_id: OPERATION.into(),
        sandbox_id: "sbx_archive".into(),
        source_sha256: hash(),
        cohort_sha256: hash(),
        home_identity: hash(),
        roots_sha256: hash(),
        epoch: 1,
        qualified_at: qualified_at.into(),
        expires_at: expires_at.into(),
        writer_matrix_sha256: hash(),
        provider_finality_sha256: hash(),
        physical_fence_sha256: hash(),
        retirement_intent_sha256: hash(),
    }
}

#[test]
fn a_release_is_open_from_its_first_second_to_before_its_last() {
    let window = archive_release_window(1, 2);
    assert_eq!((window.opened, window.from), ("$lte", 1));
    assert_eq!((window.open, window.until), ("$lt", 2));
    let request = archived(true).request;
    let start = DateTime::from_millis(1_767_225_600_000);
    let end = DateTime::from_millis(1_767_229_200_000);
    assert_eq!(
        release_filter(&request, &authority(NOW, LATER)).unwrap(),
        doc! {
            "_id": "sbx_archive",
            "record.lifecycle.retirement_archive.operation_id": OPERATION,
            "record.lifecycle.retirement_archive.exclusion_sha256": "e".repeat(64),
            "$expr": {"$and": [
                {"$lte": [start, "$$NOW"]},
                {"$lt": ["$$NOW", end]},
            ]},
        }
    );
}

#[test]
fn a_release_time_beyond_the_database_is_refused() {
    assert_eq!(archive_release_millis(0), Some(0));
    assert_eq!(
        archive_release_millis(9_223_372_036_854_775),
        Some(9_223_372_036_854_775_000)
    );
    assert_eq!(archive_release_millis(9_223_372_036_854_776), None);
    assert_eq!(archive_release_millis(u64::MAX), None);
    let request = archived(true).request;
    for (from, until) in [("yesterday", LATER), (NOW, "tomorrow")] {
        assert_eq!(
            release_filter(&request, &authority(from, until)),
            Err(REFUSED)
        );
    }
}
