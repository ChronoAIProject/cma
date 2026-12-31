use cma_core_store::guarded::{FenceCheck, GuardedWriteError};
use cma_core_store::sandbox_storage::runtime_loss::rules::{
    direct_revive, lease_column, loss_marks, loss_replacement, loss_revive, revive_confirmed,
    revive_in_flight, AdmittedField, DirectRevive, LeaseColumn, LossMarks, LossReplacement,
    LossRevive, ReviveFacts, ReviveRow,
};
use cma_core_store::sandbox_storage::runtime_loss::{
    native_revive_lease, revive_admission_stored, LossSchema, LossWrite, LossWritten,
};
use cma_core_store::sandbox_storage::sandbox_records::SandboxRowSchema;
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::CoreStore;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    store::{SandboxRuntimeLossRequest, SandboxStoreError},
    RuntimeBinding, Sandbox, SandboxHome, SandboxHomeRecovery, SandboxStatus,
};
use layer2_core::SandboxId;
use layer3_adapter::{
    agent_sandbox::{NativePoolClaim, NativePoolHomeOrigin},
    HomeVolumeReceipt,
};
use mongodb::bson::{doc, Bson, Document};

use super::scripted_server::{accepted, found, matched, server, Commands};

const SANDBOX: &str = "sbx-fixture";
const IMAGE: &str = "fixture_image";
const OBSERVATION: &str = "fixture_observation";
const RESET: &[&str] = &["op_retry_at_ms", "op_rollback_cause"];
const ACTION: &str = "native_retirement_action_v1";
const NOW: &str = "2026-09-05T00:00:00Z";

fn schema() -> LossSchema {
    LossSchema {
        row: SandboxRowSchema {
            version: |_| 1,
            read: |_| Err("unused".into()),
            take: |_| Err("unused".into()),
            hydrate: |_, _| Ok(()),
            add_generation: |_, _| Ok(()),
            generation_matches: |_, _| Ok(true),
            quarantined: |_| false,
            detached_home: |_, _| Ok(()),
        },
        image: IMAGE,
        observation: OBSERVATION,
        reset: RESET,
    }
}

/// A Home of the native pool, with the claim that owns it.
fn home() -> SandboxHome {
    let cleanup = super::create_terminal_custody::cleanup_fixture();
    let request = cleanup.request.home.clone();
    let claim = NativePoolClaim {
        request: cleanup.request,
        name: "claim-a".into(),
        uid: "claim-uid".into(),
        resource_version: "3".into(),
        sandbox_name: Some("cma-pool-1-abc".into()),
    };
    let origin = NativePoolHomeOrigin::new(claim, "sbx-uid".into(), "pvc-uid".into());
    let receipt = HomeVolumeReceipt {
        native_authority: Some(Box::new(origin)),
        volume_id: request.volume_id.clone(),
        request_sha256: request.computed_sha256(),
        storage_reference: "home-cma-pool-1-abc".into(),
        storage_generation: "pvc-uid".into(),
    };
    SandboxHome {
        request,
        receipt: Some(receipt),
        released: false,
        native_pool: None,
    }
}

fn active() -> Sandbox {
    let mut sandbox = super::legacy_receipts::sandbox(SANDBOX);
    sandbox.status = SandboxStatus::Active;
    sandbox.retired_at = None;
    sandbox.credential.delivered = false;
    sandbox.lifecycle.runtime_generation_high_water = 8;
    sandbox.lifecycle.home = Some(Box::new(home()));
    sandbox
}

/// The same Sandbox with a revive in flight on its suspended runtime.
fn reviving() -> Sandbox {
    let mut sandbox = active();
    let kind = MajorOpKind::ReviveSandbox;
    let lease = ActiveOpLease::successor(None, "revive".into(), kind, "member".into(), 1);
    sandbox.status = SandboxStatus::Reviving;
    sandbox.revision = 2;
    let attachment = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    sandbox.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: attachment.identity().unwrap(),
        source_generation: 7,
        resume_pause: None,
    }));
    sandbox.lifecycle.suspended_runtime = Some(Box::new(RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime-a".into(),
        runtime_version: "version-a".into(),
        provision_generation: Some(7),
        bound_at: NOW.into(),
    }));
    sandbox.hydrate_operation_lease(lease);
    sandbox.validate().unwrap();
    sandbox
}

fn request(retain_runtime: bool) -> SandboxRuntimeLossRequest {
    SandboxRuntimeLossRequest {
        sandbox_id: SandboxId(SANDBOX.into()),
        expected_revision: 1,
        expected_runtime: None,
        expected_lease: None,
        retain_runtime,
        native_retirement_finality: false,
        interruption_cause: Default::default(),
        observed_at: NOW.into(),
    }
}

fn write<'a>(
    current: &'a Sandbox,
    row: &'a Document,
    next: &'a Sandbox,
    request: &'a SandboxRuntimeLossRequest,
) -> LossWrite<'a> {
    LossWrite {
        current,
        row,
        next,
        request,
        expected_revision: 1,
        last_seq: 5,
        image: None,
        retirement: None,
    }
}

fn epoch(row: &Document) -> Result<u64, ApplyError> {
    Ok(row.get_i64("owner_epoch").unwrap_or(0) as u64)
}

fn retained(
    _: &Document,
    source: &Sandbox,
    next: &Sandbox,
    lease: &ActiveOpLease,
    epoch: u64,
) -> Result<Document, ApplyError> {
    let revisions = [source.revision, next.revision, lease.op_fence, epoch].map(|n| n as i64);
    Ok(doc! {"retained_fixture": revisions.to_vec()})
}

/// Write against a server whose update matches as many rows as the test says.
async fn replaced(
    write: LossWrite<'_>,
    rows: i32,
    stored: Option<Document>,
) -> (Result<LossWritten, ApplyError>, Commands) {
    let (client, commands) = server(move |name, _| match name {
        "update" => matched(rows),
        "find" => found(stored.clone()),
        _ => accepted(),
    })
    .await;
    let mut session = client.start_session().await.unwrap();
    let store = CoreStore::new(client.database("fixture"));
    // The caller runs this write inside an async trait, which needs a future that can move.
    let end: BoxFuture<'_, _> =
        Box::pin(store.replace_lost_runtime(&mut session, schema(), write, epoch, retained));
    (end.await, commands)
}

/// The filter and the stages of the only update.
fn sent(commands: &Commands) -> (Document, Vec<Document>) {
    let commands = commands.lock().unwrap();
    let mut updates = commands
        .iter()
        .filter(|command| command.contains_key("update"));
    let update = updates.next().unwrap();
    assert!(updates.next().is_none());
    assert_eq!(update.get_str("update").unwrap(), "sandboxes");
    let update = update.get_array("updates").unwrap()[0]
        .as_document()
        .unwrap();
    let stages = update.get_array("u").unwrap().iter();
    let stages = stages
        .map(|stage| stage.as_document().unwrap().clone())
        .collect();
    (update.get_document("q").unwrap().clone(), stages)
}

/// The predicate that this write adds to the fence and the status.
fn predicate(filter: &Document) -> Document {
    let conditions = filter.get_array("$and").unwrap().iter();
    let mut conditions = conditions.map(|condition| condition.as_document().unwrap());
    conditions
        .find(|condition| condition.contains_key("last_seq"))
        .unwrap()
        .clone()
}

/// The value that a stage stores without any condition.
fn literal<'a>(stages: &'a [Document], field: &str) -> Option<&'a Bson> {
    let set = stages[0].get_document("$set").unwrap();
    set.get(field)
        .map(|value| value.as_document().unwrap().get("$literal").unwrap())
}

fn cleared(stages: &[Document]) -> Vec<Vec<&str>> {
    let names = stages[1..]
        .iter()
        .map(|stage| stage.get_array("$unset").unwrap());
    names
        .map(|names| names.iter().map(|name| name.as_str().unwrap()).collect())
        .collect()
}

fn refusal(end: Result<LossWritten, ApplyError>) -> SandboxStoreError {
    match end {
        Err(ApplyError::Domain(error)) => error,
        Err(ApplyError::Driver(error)) => panic!("unexpected driver error {error}"),
        Ok(_) => panic!("expected a refusal"),
    }
}

#[tokio::test]
async fn a_direct_revive_is_stored_with_its_routing_fields() {
    let (current, next, loss) = (active(), reviving(), request(false));
    let shard = i32::from(layer2_core::sandbox_shard_id(SANDBOX));
    let lease = mongodb::bson::serialize_to_bson(next.in_flight_operation().unwrap()).unwrap();
    for (row, stored_epoch) in [
        (doc! {}, Bson::Null),
        (doc! {"shard_id": Bson::Null}, Bson::Null),
        (
            doc! {"shard_id": shard, "owner_epoch": 3_i64},
            Bson::Int64(3),
        ),
        (doc! {"shard_id": i64::from(shard)}, Bson::Null),
    ] {
        let mut loss_write = write(&current, &row, &next, &loss);
        loss_write.image = Some("image-a");
        let (end, commands) = replaced(loss_write, 1, None).await;
        let admission = match end.unwrap() {
            LossWritten::Stored(Some(admission)) => admission,
            _ => panic!("expected the fields of a revive"),
        };
        let expected = doc! {
            "op_lease": lease.clone(),
            "shard_id": shard,
            "owner_epoch": stored_epoch,
            "runtime_generation": 8_i64,
            "op_attempt": 0_i64,
            "op_quiescence_target": {
                "kind": "allocation",
                "allocation_id": SANDBOX,
                "claim": {"uid": "claim-uid", "resource_version": "3"},
                "controller": Bson::Null,
            },
        };
        assert_eq!(admission, expected);
        let (_, stages) = sent(&commands);
        for (field, value) in &expected {
            assert_eq!(literal(&stages, field), Some(value), "{field}");
        }
        let image = Bson::Document(doc! {"operation_id": "revive", "image": "image-a"});
        assert_eq!(literal(&stages, IMAGE), Some(&image));
        // The new image stays, and only the fields of the operation before it go.
        assert_eq!(cleared(&stages), [RESET.to_vec()]);
    }
}

#[tokio::test]
async fn a_row_of_another_shard_is_refused_before_the_write() {
    let (current, next, loss) = (active(), reviving(), request(false));
    let shard = i32::from(layer2_core::sandbox_shard_id(SANDBOX));
    for stored in [
        Bson::Int32(shard + 1),
        Bson::Int64(-1),
        Bson::String(shard.to_string()),
    ] {
        let row = doc! {"shard_id": stored};
        let (end, commands) = replaced(write(&current, &row, &next, &loss), 1, None).await;
        let text = "Sandbox shard disagrees with its identity";
        assert_eq!(refusal(end), SandboxStoreError::Corrupt(text.into()));
        assert!(commands.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_retained_revive_is_stored_as_its_owner_projects_it() {
    let (current, next, loss) = (active(), reviving(), request(true));
    // Another owner checks the shard of a retained revive.
    let row = doc! {"shard_id": -1, "owner_epoch": 4_i64};
    let (end, commands) = replaced(write(&current, &row, &next, &loss), 1, None).await;
    let lease = mongodb::bson::serialize_to_bson(next.in_flight_operation().unwrap()).unwrap();
    let expected = doc! {"retained_fixture": [1_i64, 2_i64, 1_i64, 4_i64], "op_lease": lease};
    assert!(matches!(end, Ok(LossWritten::Stored(Some(admission))) if admission == expected));
    let (filter, stages) = sent(&commands);
    let revisions = Bson::from(vec![1_i64, 2, 1, 4]);
    assert_eq!(literal(&stages, "retained_fixture"), Some(&revisions));
    assert_eq!(cleared(&stages), [RESET.to_vec(), vec![IMAGE]]);
    assert_eq!(predicate(&filter).get("owner_epoch"), Some(&Bson::Int64(4)));
}

#[tokio::test]
async fn the_write_matches_only_the_row_that_was_read() {
    let (mut current, next, mut loss) = (active(), active(), request(false));
    let missing = || doc! {"$exists": false};
    let base = doc! {
        "document_schema_version": {"$in": [1_i64, 2, 3]},
        "channel_reuse_cleanup_execution": missing(),
        ACTION: missing(),
        "revision": 1_i64,
        "op_lease": missing(),
        "record.runtime": Bson::Null,
        "last_seq": 5_i64,
    };
    let versions = |mut predicate: Document| {
        // The accepted versions of a row have their own tests.
        assert!(predicate.contains_key("document_schema_version"));
        predicate.insert(
            "document_schema_version",
            base.get("document_schema_version").unwrap(),
        );
        predicate
    };
    let with = |pairs: Document| {
        let mut changed = base.clone();
        changed.extend(pairs);
        changed
    };
    let plain = doc! {"owner_epoch": 9_i64};
    let (end, commands) = replaced(write(&current, &plain, &next, &loss), 1, None).await;
    assert!(matches!(end, Ok(LossWritten::Stored(None))));
    // Without a revive the owner epoch may change under the write.
    let (filter, stages) = sent(&commands);
    assert_eq!(versions(predicate(&filter)), base);
    assert_eq!(filter.get_str("_id").unwrap(), SANDBOX);
    assert_eq!(cleared(&stages), [[IMAGE]]);

    // A stored null, a stored lease and a retirement action are matched as they are stored.
    let null = doc! {"op_lease": Bson::Null};
    let (_, commands) = replaced(write(&current, &null, &next, &loss), 1, None).await;
    let expected = with(doc! {"op_lease": {"$type": "null"}});
    assert_eq!(versions(predicate(&sent(&commands).0)), expected);
    let kind = MajorOpKind::PauseSandbox;
    let lease = ActiveOpLease::successor(None, "pause".into(), kind, "member".into(), 1).unwrap();
    current.hydrate_operation_lease(Some(lease.clone()));
    let runtime = RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime-a".into(),
        runtime_version: "version-a".into(),
        provision_generation: None,
        bound_at: NOW.into(),
    };
    loss.expected_runtime = Some(runtime.clone());
    let lease = mongodb::bson::serialize_to_bson(&lease).unwrap();
    let row = doc! {"op_lease": lease.clone()};
    let mut loss_write = write(&current, &row, &next, &loss);
    loss_write.retirement = Some(Bson::Document(doc! {"attempt": 2}));
    let (_, commands) = replaced(loss_write, 1, None).await;
    let (filter, stages) = sent(&commands);
    let runtime = mongodb::bson::serialize_to_bson(&runtime).unwrap();
    let expected =
        with(doc! {"op_lease": lease, ACTION: {"attempt": 2}, "record.runtime": runtime});
    assert_eq!(versions(predicate(&filter)), expected);
    assert_eq!(filter.get("op_lease.op_fence"), Some(&Bson::Int64(1)));
    // The completed action goes together with what its receiver reported.
    assert_eq!(cleared(&stages), [vec![IMAGE], vec![ACTION, OBSERVATION]]);
}

#[tokio::test]
async fn the_operation_lease_is_written_only_when_it_changed() {
    let (current, loss, row) = (active(), request(false), doc! {});
    let (_, commands) = replaced(write(&current, &row, &current, &loss), 1, None).await;
    assert_eq!(literal(&sent(&commands).1, "op_lease"), None);
    let mut leased = active();
    let kind = MajorOpKind::PauseSandbox;
    leased.hydrate_operation_lease(ActiveOpLease::successor(
        None,
        "pause".into(),
        kind,
        "member".into(),
        1,
    ));
    let (_, commands) = replaced(write(&leased, &row, &current, &loss), 1, None).await;
    assert_eq!(literal(&sent(&commands).1, "op_lease"), Some(&Bson::Null));
}

#[tokio::test]
async fn an_image_without_its_revive_is_refused_before_the_write() {
    let (current, loss, row) = (active(), request(false), doc! {});
    let mut loss_write = write(&current, &row, &current, &loss);
    loss_write.image = Some("image-a");
    let (end, commands) = replaced(loss_write, 1, None).await;
    let text = "recovery operation is absent";
    assert_eq!(refusal(end), SandboxStoreError::Corrupt(text.into()));
    assert!(commands.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_missed_write_names_the_fence_that_it_met() {
    let (current, loss, row) = (active(), request(false), doc! {});
    let fenced = |fence: i64| Some(doc! {"_id": SANDBOX, "op_lease": {"op_fence": fence}});
    let unleased = Some(doc! {"_id": SANDBOX});
    for (stored, stale) in [(fenced(1), true), (unleased, false), (None, false)] {
        let (end, _) = replaced(write(&current, &row, &current, &loss), 0, stored).await;
        match end.unwrap() {
            LossWritten::Stale => assert!(stale),
            LossWritten::Superseded => assert!(!stale),
            LossWritten::Stored(_) => panic!("nothing matched"),
        }
    }
    let mut leased = active();
    let kind = MajorOpKind::PauseSandbox;
    leased.hydrate_operation_lease(ActiveOpLease::successor(
        None,
        "pause".into(),
        kind,
        "member".into(),
        1,
    ));
    let (client, commands) = server(move |name, _| match name {
        "update" => matched(0),
        "find" => found(fenced(1)),
        _ => accepted(),
    })
    .await;
    let mut session = client.start_session().await.unwrap();
    let store = CoreStore::new(client.database("fixture"));
    let end = store
        .guarded_recovery_replacement(&mut session, &leased, doc! {}, vec![doc! {"$set": {}}])
        .await;
    assert_eq!(end.unwrap(), FenceCheck::Superseded);
    let reads = commands.lock().unwrap();
    let reads = reads.iter().filter(|command| command.contains_key("find"));
    assert_eq!(reads.count(), 1);
}

#[tokio::test]
async fn a_guard_that_cannot_be_encoded_is_corrupt() {
    let (mut current, next, loss, row) = (active(), active(), request(false), doc! {});
    let kind = MajorOpKind::PauseSandbox;
    let mut lease =
        ActiveOpLease::successor(None, "pause".into(), kind, "member".into(), 1).unwrap();
    lease.op_fence = u64::MAX;
    current.hydrate_operation_lease(Some(lease));
    let (end, _) = replaced(write(&current, &row, &next, &loss), 1, None).await;
    assert!(matches!(refusal(end), SandboxStoreError::Corrupt(_)));
    // A revision or a sequence that no row can hold is not this row.
    let current = active();
    let mut loss_write = write(&current, &row, &next, &loss);
    loss_write.expected_revision = u64::MAX;
    assert_eq!(
        refusal(replaced(loss_write, 1, None).await.0),
        SandboxStoreError::Conflict
    );
    let mut loss_write = write(&current, &row, &next, &loss);
    loss_write.last_seq = u64::MAX;
    let end = replaced(loss_write, 1, None).await.0;
    assert_eq!(refusal(end), SandboxStoreError::SequenceConflict);
    let (client, _) = server(|name, _| match name {
        "update" => super::scripted_server::failure(2, false),
        _ => accepted(),
    })
    .await;
    let mut session = client.start_session().await.unwrap();
    let store = CoreStore::new(client.database("fixture"));
    let end = store
        .guarded_recovery_replacement(&mut session, &current, doc! {}, vec![doc! {"$set": {}}])
        .await;
    assert!(matches!(end, Err(GuardedWriteError::Mongo(_))));
}

#[test]
fn only_a_revive_is_in_flight() {
    use MajorOpKind::*;
    for kind in [
        ClaimPreparedSandbox,
        ProvisionSandbox,
        RemoveWorkspace,
        StopAgent,
        PauseSandbox,
        UpdateSandboxImage,
        RetireSandbox,
    ] {
        assert_eq!(revive_in_flight(Some((kind, "lease"))), None, "{kind:?}");
    }
    let revive = Some((ReviveSandbox, "lease"));
    assert_eq!(revive_in_flight(revive), Some("lease"));
    assert_eq!(revive_in_flight::<u8>(None), None);
    // The same Sandbox with the same lease of a pause has no revive.
    let next = reviving();
    let mut lease = next.in_flight_operation().unwrap().clone();
    lease.op_kind = PauseSandbox;
    let mut pausing = next.clone();
    pausing.status = SandboxStatus::Pausing;
    pausing.hydrate_operation_lease(Some(lease));
    assert!(pausing.in_flight_operation().is_some());
    for retain in [false, true] {
        assert_eq!(native_revive_lease(&pausing, &request(retain)), None);
    }
    assert!(native_revive_lease(&next, &request(true)).is_some());
}

#[test]
fn a_lease_column_is_omitted_only_for_an_equal_lease() {
    let same = |a: &u8, b: &u8| a == b;
    for (current, next, column) in [
        (None, None, LeaseColumn::Omitted),
        (Some(&4), Some(&4), LeaseColumn::Omitted),
        (Some(&4), Some(&5), LeaseColumn::Set(Some(&5))),
        (None, Some(&5), LeaseColumn::Set(Some(&5))),
        (Some(&4), None, LeaseColumn::Set(None)),
    ] {
        assert_eq!(lease_column(current, next, same), column);
    }
}

#[test]
fn only_a_kept_native_claim_makes_a_retained_revive() {
    let facts = |bits: [bool; 4]| ReviveFacts {
        in_flight: bits[0],
        retains_runtime: bits[1],
        suspended: bits[2],
        native_claim: bits[3],
    };
    for bits in (0..16).map(|n: u8| [0, 1, 2, 3].map(|bit| n >> bit & 1 == 1)) {
        let expected = match bits {
            [false, ..] => LossRevive::None,
            [true, true, true, true] => LossRevive::Retained,
            _ => LossRevive::Direct,
        };
        assert_eq!(loss_revive(facts(bits)), expected, "{bits:?}");
    }
    let next = reviving();
    let lease = next.in_flight_operation();
    assert!(lease.is_some());
    assert_eq!(native_revive_lease(&next, &request(true)), lease);
    assert_eq!(native_revive_lease(&next, &request(false)), None);
    let mut resumed = next.clone();
    resumed.lifecycle.suspended_runtime = None;
    let mut homeless = next.clone();
    homeless.lifecycle.home = None;
    let mut released = next.clone();
    released.lifecycle.home.as_mut().unwrap().released = true;
    let mut idle = next;
    idle.status = SandboxStatus::Active;
    for other in [resumed, homeless, released, idle] {
        assert_eq!(native_revive_lease(&other, &request(true)), None);
    }
}

#[test]
fn a_missed_write_reads_the_fence_once() {
    for stale in [None, Some(false), Some(true)] {
        assert_eq!(loss_replacement(1, stale), LossReplacement::Stored);
    }
    for matched in [0, 2] {
        assert_eq!(loss_replacement(matched, None), LossReplacement::ReadFence);
        assert_eq!(
            loss_replacement(matched, Some(true)),
            LossReplacement::Stale
        );
        assert_eq!(
            loss_replacement(matched, Some(false)),
            LossReplacement::Superseded
        );
    }
}

#[test]
fn an_image_needs_its_revive() {
    for retires in [false, true] {
        assert_eq!(loss_marks(false, true, retires), None);
        for (revives, image) in [(false, false), (true, false), (true, true)] {
            let marks = LossMarks {
                revives,
                clears_image: !image,
                retires,
            };
            assert_eq!(loss_marks(revives, image, retires), Some(marks));
        }
    }
}

#[test]
fn a_direct_revive_names_only_a_kept_claim() {
    for (epoch, stored) in [(0, None), (1, Some(1)), (i64::MAX, Some(i64::MAX))] {
        for (home, names_claim) in [
            (None, false),
            (Some((false, false)), false),
            (Some((false, true)), true),
            (Some((true, false)), false),
            (Some((true, true)), false),
        ] {
            let expected = DirectRevive {
                epoch: stored,
                names_claim,
            };
            assert_eq!(direct_revive(epoch, home), expected, "{home:?}");
        }
    }
}

#[test]
fn a_revive_needs_its_stored_row() {
    let field = |name, stored| AdmittedField { name, stored };
    let confirmed = |fields: &[AdmittedField<'_>], reset_present: &[bool]| {
        let row = ReviveRow {
            fields,
            reset_present,
        };
        assert!(revive_confirmed(false, Some(row)));
        revive_confirmed(true, Some(row))
    };
    assert!(revive_confirmed(false, None) && !revive_confirmed(true, None));
    let kept = field("op_attempt", Some(true));
    for record in [None, Some(false), Some(true)] {
        let record = field("record", record);
        assert!(confirmed(&[kept, record], &[false, false]));
        assert!(!confirmed(&[kept, record], &[false, true]));
        // Every field counts, wherever it stands, and only the literal name is left out.
        for name in ["owner_epoch", "record.runtime", "records"] {
            for lost in [None, Some(false)].map(|stored| field(name, stored)) {
                assert!(!confirmed(&[lost, kept, record], &[]));
                assert!(!confirmed(&[kept, record, lost], &[]));
            }
        }
    }
    assert!(confirmed(&[], &[]));

    let admission = doc! {"op_attempt": 0_i64, "owner_epoch": Bson::Null, "record": {"old": true}};
    let stored = |row: Option<&Document>| revive_admission_stored(Some(&admission), row, RESET);
    // The caller compares the record, and a later writer may add other fields.
    let exact = doc! {"op_attempt": 0_i64, "owner_epoch": Bson::Null, "record": {}, "other": 1};
    assert!(stored(Some(&exact)));
    assert!(!stored(None));
    assert!(revive_admission_stored(None, None, RESET));
    let mut missing = exact.clone();
    missing.remove("owner_epoch");
    let mut advanced = exact.clone();
    advanced.insert("op_attempt", 1_i64);
    let mut old = exact.clone();
    old.insert("op_rollback_cause", Bson::Null);
    for row in [missing, advanced, old] {
        assert!(!stored(Some(&row)));
    }
}
