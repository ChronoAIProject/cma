use super::retained_provider_readback::retained_source;
use super::retained_revive_readback::unreachable_session;
use cma_core_store::sandbox_transactions::launch_grant_repair::{
    claim_is_admitted, repair_fields, repair_filter, repair_lease, repair_operation_id,
    repaired_row_filter, repairs_exactly,
};
use cma_core_store::sandbox_transactions::operator_retirement_rules::CredentialOwner;
use cma_core_store::sandbox_transactions::sandbox_save::{
    aggregate_follows, changed_request_release, guard_repaired_launch, replaces_expected_row,
    saved_row_filter, stored_sequence, PutMintGuard, SandboxSave, SandboxSaveCalls,
};
use cma_core_store::sandbox_transactions::sandbox_save_rules::{
    missing_row, repair_guard, revision_follows, save_failure, staged_revive, MissingRow,
    RepairGuard, SaveFailure,
};
use cma_core_store::sandbox_transactions::takeover_guards::create_guard;
use cma_core_store::sandbox_transactions::ApplyError;
use cma_sandbox_domain::outbox_debt::GuardRef;
use layer2_core::ids::ServiceId;
use layer2_core::released_runtime::ReleasedLane;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    ProvisioningExecution, RuntimeBinding, Sandbox, SandboxCredentialSource, SandboxEventKind,
    SandboxOrigin, SandboxRuntimeImageOrigin, SandboxRuntimeUpdateRequest,
    SandboxRuntimeUpdateState, SandboxStatus, TypedFailure,
};
use layer2_core::DeterministicKeyTree;
use layer3_adapter::ReleasedRuntime;
use mongodb::bson::{doc, serialize_to_document, Bson, Document};
use std::sync::LazyLock;

const AT: &str = "2026-01-02T00:00:00Z";
const LAUNCH: &str = "launch";
const FAILED_TO_PROVISIONING: SandboxEventKind = SandboxEventKind::StatusChanged {
    from: SandboxStatus::Failed,
    to: SandboxStatus::Provisioning,
};

fn conflicts<T>(result: Result<T, SandboxStoreError>) -> bool {
    matches!(result, Err(SandboxStoreError::Conflict))
}

fn refused<T>(result: Result<T, ApplyError>) -> bool {
    matches!(result, Err(ApplyError::Domain(SandboxStoreError::Conflict)))
}

/// A launch of a Trigger that failed on a missing service grant.
fn failed() -> Sandbox {
    // Each reserved Home is a new one, so every row of a test shares this source.
    static SOURCE: LazyLock<Sandbox> = LazyLock::new(retained_source);
    let mut sandbox = SOURCE.clone();
    let home = sandbox.lifecycle.home.take();
    sandbox.lifecycle = Default::default();
    sandbox.lifecycle.home = home;
    sandbox.lifecycle.runtime_generation_high_water = 1;
    sandbox.origin = SandboxOrigin::Trigger {
        launch_id: LAUNCH.into(),
    };
    sandbox.runtime = Some(RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        provision_generation: Some(1),
        bound_at: "2026-01-01T00:00:00Z".into(),
    });
    sandbox.profile.content.service_scopes = vec![ServiceId::new("github")];
    sandbox.credential.reaches = sandbox.profile.content.service_scopes.clone();
    sandbox.credential.current = None;
    sandbox.credential.key_generation = 0;
    sandbox.credential.delivered = false;
    sandbox.retired_at = None;
    sandbox.status = SandboxStatus::Failed;
    sandbox.failure = Some(TypedFailure {
        class: "service_not_granted".into(),
        detail: "github".into(),
    });
    sandbox.updated_at = "2026-01-01T00:00:00Z".into();
    sandbox.work.ready_at = "2026-01-01T00:00:00Z".into();
    sandbox.work.attempts = 0;
    sandbox.work.lease = None;
    sandbox.work.execution = Some(ProvisioningExecution::default());
    sandbox
}

fn proposed(failed: &Sandbox) -> ActiveOpLease {
    repair_lease(failed, LAUNCH, "member".into(), 1_000).unwrap()
}

/// The exact successor of the failed launch.
fn repaired(failed: &Sandbox) -> Sandbox {
    let mut next = failed.clone();
    next.repair_service_grant_failure(LAUNCH, AT.into(), proposed(failed))
        .unwrap();
    next
}

fn save<'a>(sandbox: &'a Sandbox, event: &'a SandboxEventKind) -> SandboxSave<'a> {
    SandboxSave {
        command_revival: None,
        released_runtime: None,
        expected_revision: sandbox.revision - 1,
        sandbox,
        event_at: AT,
        event,
        credit: None,
    }
}

/// A store whose steps must not run.
fn unused_calls() -> SandboxSaveCalls<'static, (), (), ()> {
    SandboxSaveCalls {
        store: &(),
        decode: |_| panic!("no row was read"),
        encode: |_| panic!("no row is written"),
        preserve_custody: |_, _, _| panic!("no custody was read"),
        fence_release: |_, _, _, _| panic!("no release is fenced"),
        fence_command: |_, _, _| panic!("no command is fenced"),
        stage_command_revive: |_, _, _, _, _| panic!("no Revive is staged"),
        routed_member: |_, _| panic!("no member is read"),
        read_profile: |_, _, _| panic!("no profile is read"),
        check_credit: |_, _, _, _| panic!("no payer is judged"),
        put_mint_guard: |_, _, _, _| panic!("no guard is written"),
        record_usage: |_, _, _, _| panic!("no usage is written"),
    }
}

/// The guard as the debt owner received it.
type Placed = (GuardRef, i64);

#[tokio::test]
async fn only_a_managed_credential_is_guarded() {
    let (_, _, mut session) = unreachable_session().await;
    let place: PutMintGuard<(), Placed> =
        |_, _, guard, at| Box::pin(async move { Ok((guard, at)) });
    let mut next = repaired(&failed());
    next.credential.source = SandboxCredentialSource::Managed;
    let lease = next.operation_lease().unwrap().clone();
    let (guard, at) = guard_repaired_launch(&(), &mut session, &next, place)
        .await
        .unwrap()
        .unwrap();
    // The guard belongs to the new operation and dates from its admission.
    assert_eq!(guard, create_guard(&lease, &next));
    assert_eq!(guard.origin.op_id, lease.op_id);
    assert_eq!(
        guard.mint_key,
        lease
            .effect_keys(next.id.as_str())
            .credential_issuance_key()
    );
    assert_eq!(at + 5_000, lease.lease_until_ms);

    // A supplied credential is not issued again, whatever the lease is.
    let refuse: PutMintGuard<(), Placed> = |_, _, _, _| panic!("no guard is placed");
    let mut supplied = next.clone();
    supplied.credential.source = SandboxCredentialSource::Provided {
        key_sha256: "a".repeat(64),
    };
    for lease in [Some(lease), None] {
        supplied.hydrate_operation_lease(lease);
        assert!(matches!(
            guard_repaired_launch(&(), &mut session, &supplied, refuse).await,
            Ok(None)
        ));
    }
    // A managed one is never issued without its operation.
    next.hydrate_operation_lease(None);
    assert!(refused(
        guard_repaired_launch(&(), &mut session, &next, refuse).await
    ));
    assert_eq!(
        repair_guard(CredentialOwner::ManagedConnection, Some(((), 5_100)), 5_000),
        RepairGuard::Placed {
            lease: (),
            admitted_at_ms: 100
        }
    );
    assert_eq!(
        repair_guard(CredentialOwner::Managed, Some(((), i64::MIN)), 1),
        RepairGuard::Refused
    );
}

#[tokio::test]
async fn a_save_stores_the_next_revision_only() {
    assert!(revision_follows(0, 1) && revision_follows(u64::MAX - 1, u64::MAX));
    assert!(!revision_follows(1, 1) && !revision_follows(1, 3) && !revision_follows(u64::MAX, 0));
    let (_, core, mut session) = unreachable_session().await;
    let next = repaired(&failed());
    for expected_revision in [next.revision, next.revision - 2, u64::MAX] {
        let save = SandboxSave {
            expected_revision,
            ..save(&next, &FAILED_TO_PROVISIONING)
        };
        let saved = core.save_sandbox_in(&mut session, save, unused_calls());
        assert!(refused(saved.await));
    }
    // The right revision is asked for, and an unanswered read stays with the driver.
    let saved = core.save_sandbox_in(
        &mut session,
        save(&next, &FAILED_TO_PROVISIONING),
        unused_calls(),
    );
    assert!(matches!(saved.await, Err(ApplyError::Driver(_))));
}

#[test]
fn a_row_of_another_schema_is_a_conflict() {
    assert_eq!(missing_row(true), MissingRow::OtherSchema);
    assert_eq!(missing_row(false), MissingRow::Absent);
}

#[test]
fn a_save_keeps_both_origins() {
    let current = failed();
    let next = repaired(&current);
    let expected = current.revision;
    assert!(replaces_expected_row(&current, &next, expected));
    assert!(!replaces_expected_row(&current, &next, expected + 1));
    let mut imaged = next.clone();
    imaged.lifecycle.runtime_image_origin = Some(SandboxRuntimeImageOrigin::ManagedDesktop);
    assert!(!replaces_expected_row(&current, &imaged, expected));
    let mut machined = next;
    machined.lifecycle.trigger_machine_image = Some("machine".into());
    assert!(!replaces_expected_row(&current, &machined, expected));
}

#[test]
fn a_changed_update_request_is_fenced() {
    let release = ReleasedRuntime {
        revision: 3,
        agent: "agent@sha256:a".into(),
        machine: None,
        lane_revisions: None,
    };
    let mut current = failed();
    current.profile.content.runtime_image = None;
    current.lifecycle.runtime_image_origin = Some(SandboxRuntimeImageOrigin::ManagedDesktop);
    let mut next = current.clone();
    next.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
        checked_at: AT.into(),
        observed_version: "image".into(),
        request: Some(SandboxRuntimeUpdateRequest {
            target_version: "image".into(),
            requested_at: AT.into(),
            automatic: false,
            started_at: None,
            completed_at: None,
            failed_at: None,
            failure: None,
            retained_transition: None,
        }),
    });
    let save = |sandbox, released_runtime| SandboxSave {
        released_runtime,
        ..save(sandbox, &FAILED_TO_PROVISIONING)
    };
    let fenced = changed_request_release(&current, save(&next, Some(&release)));
    assert_eq!(fenced, Some((&release, ReleasedLane::Agent)));
    assert!(changed_request_release(&current, save(&current, Some(&release))).is_none());
    assert!(changed_request_release(&current, save(&next, None)).is_none());
    // An image of the user has no released lane.
    let mut selected = current.clone();
    selected.lifecycle.runtime_image_origin = Some(SandboxRuntimeImageOrigin::UserSelected);
    assert!(changed_request_release(&selected, save(&next, Some(&release))).is_none());
}

#[test]
fn only_a_paused_sandbox_is_revived_by_a_command() {
    let all = [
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
    for current in all {
        for next in all {
            let own = current == SandboxStatus::Paused && next == SandboxStatus::Reviving;
            assert_eq!(staged_revive(Some(7), current, next), own.then_some(7));
            assert_eq!(staged_revive(None::<u8>, current, next), None);
        }
    }
}

#[test]
fn the_aggregate_refuses_a_foreign_change() {
    let current = failed();
    let next = repaired(&current);
    assert!(aggregate_follows(&current, save(&next, &FAILED_TO_PROVISIONING)).is_ok());
    let mut lowered = next.clone();
    lowered.lifecycle.runtime_generation_high_water = 0;
    let mut widened = next;
    widened.credential.reaches.push(ServiceId::new("slack"));
    for changed in [&lowered, &widened] {
        assert!(refused(aggregate_follows(
            &current,
            save(changed, &FAILED_TO_PROVISIONING)
        )));
    }
}

#[test]
fn a_save_reads_its_last_sequence() {
    assert_eq!(stored_sequence(&doc! {"last_seq": 7_i64}).ok(), Some(7));
    let refusal = |row: Document| match stored_sequence(&row) {
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(detail))) => detail,
        _ => panic!("the sequence was read"),
    };
    assert_eq!(
        refusal(doc! {"last_seq": -1_i64}),
        "sandbox event sequence must not be negative"
    );
    for row in [doc! {}, doc! {"last_seq": 7_i32}, doc! {"last_seq": "7"}] {
        assert!(!refusal(row).is_empty());
    }
}

#[test]
fn a_save_names_the_exact_row() {
    let next = repaired(&failed());
    let filter = |save, previous| {
        let origin = ("trigger", Bson::String(LAUNCH.into()), Bson::Null);
        saved_row_filter(save, previous, origin)
    };
    let own = filter(save(&next, &FAILED_TO_PROVISIONING), 4)
        .ok()
        .unwrap();
    let named = named_row(&own);
    assert_eq!(named.get_str("_id").unwrap(), next.id.as_str());
    let expected = i64::try_from(next.revision - 1).unwrap();
    assert_eq!(named.get_i64("revision").unwrap(), expected);
    assert_eq!(named.get_i64("last_seq").unwrap(), 4);
    assert_eq!(named.get_str("origin_type").unwrap(), "trigger");
    assert_eq!(named.get_str("origin_launch_id").unwrap(), LAUNCH);
    assert_eq!(named.get("origin_operation_id"), Some(&Bson::Null));
    assert_eq!(
        named
            .get_document("channel_reuse_cleanup_execution")
            .unwrap(),
        &doc! {"$exists": false}
    );
    let far = SandboxSave {
        expected_revision: u64::MAX,
        ..save(&next, &FAILED_TO_PROVISIONING)
    };
    assert!(refused(filter(far, 4)));
    assert!(matches!(
        filter(save(&next, &FAILED_TO_PROVISIONING), u64::MAX),
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
    ));
}

/// The part of a filter that names the row itself.
fn named_row(filter: &Document) -> Document {
    fn find(filter: &Document) -> Option<Document> {
        if filter.contains_key("last_seq") {
            return Some(filter.clone());
        }
        filter.values().find_map(|value| match value {
            Bson::Document(inner) => find(inner),
            Bson::Array(all) => all
                .iter()
                .find_map(|value| value.as_document().and_then(find)),
            _ => None,
        })
    }
    find(filter).expect("the filter names a row")
}

#[test]
fn a_taken_key_is_a_duplicate() {
    assert_eq!(save_failure(true), SaveFailure::Duplicate);
    assert_eq!(save_failure(false), SaveFailure::Driver);
}

#[test]
fn a_repair_derives_its_operation_from_the_failed_row() {
    let first = failed();
    let own = repair_operation_id(&first, LAUNCH);
    assert_eq!(own, repair_operation_id(&first, LAUNCH));
    assert_ne!(own, repair_operation_id(&first, "another"));
    let mut again = first.clone();
    again.hydrate_operation_lease(Some(proposed(&first)));
    assert_ne!(own, repair_operation_id(&again, LAUNCH));
    // The first repair is named by the launch alone, a later one also by the lease of the row.
    let derived = |client_key: &str| {
        DeterministicKeyTree::ingress_scope_key(
            first.owner.as_str(),
            "sandbox-launch-service-grant-repair",
            client_key,
        )
    };
    assert_eq!(own, derived("6:launch"));
    let lease = again.operation_lease().unwrap();
    assert_eq!(
        repair_operation_id(&again, LAUNCH),
        derived(&format!("6:launch:{}:{}", lease.op_fence, lease.op_id))
    );
    // The length keeps a launch apart from the operation that follows it.
    let mut other = first.clone();
    other.owner = layer2_core::SubjectId("owner-b".into());
    assert_ne!(own, repair_operation_id(&other, LAUNCH));
}

#[test]
fn a_repair_takes_the_next_lease() {
    let first = failed();
    let lease = proposed(&first);
    assert_eq!(lease.op_id, repair_operation_id(&first, LAUNCH));
    assert_eq!(lease.owner_member, "member");
    assert_eq!(lease.op_fence, 1);
    let duration = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).unwrap();
    assert_eq!(lease.lease_until_ms, 1_000 + duration);
    let mut again = first;
    again.hydrate_operation_lease(Some(lease));
    assert_eq!(proposed(&again).op_fence, 2);
}

#[test]
fn only_a_failed_launch_is_repaired() {
    let current = failed();
    let next = repaired(&current);
    let saved = doc! {"revision": 1_i64};
    let repair = |current: &Sandbox, next: &Sandbox, event: &SandboxEventKind| {
        let mut fields = doc! {"record": "saved"};
        let member = || Ok("member".to_owned());
        let filter = repair_filter(
            &doc! {},
            current,
            next,
            (AT, event),
            member,
            &mut fields,
            &saved,
        );
        filter.map(|filter| (filter, fields))
    };
    let (filter, fields) = repair(&current, &next, &FAILED_TO_PROVISIONING).unwrap();
    assert!(filter.is_some());
    assert_eq!(fields.len(), 7);
    // Every other save keeps its filter and its fields.
    let mut manual = current.clone();
    manual.origin = SandboxOrigin::Manual;
    // The operation of a lifecycle request is no launch, even with the same text.
    let mut lifecycle = current.clone();
    lifecycle.origin = SandboxOrigin::Lifecycle {
        operation_id: LAUNCH.into(),
    };
    let mut retiring = next.clone();
    retiring.status = SandboxStatus::Retiring;
    for (current, next) in [
        (&manual, &next),
        (&lifecycle, &next),
        (&current, &retiring),
        (&next, &next),
    ] {
        let (filter, fields) = repair(current, next, &FAILED_TO_PROVISIONING).unwrap();
        assert!(filter.is_none());
        assert_eq!(fields, doc! {"record": "saved"});
    }
    // A repair without its lease, with another event or with another change is refused.
    let mut unleased = next.clone();
    unleased.hydrate_operation_lease(None);
    let mut edited = next.clone();
    edited.updated_at = "2026-01-03T00:00:00Z".into();
    let other = SandboxEventKind::StatusChanged {
        from: SandboxStatus::Failed,
        to: SandboxStatus::Retiring,
    };
    assert!(conflicts(repair(
        &current,
        &unleased,
        &FAILED_TO_PROVISIONING
    )));
    assert!(conflicts(repair(
        &current,
        &edited,
        &FAILED_TO_PROVISIONING
    )));
    assert!(conflicts(repair(&current, &next, &other)));
    assert!(conflicts(repair(
        &current,
        &next,
        &SandboxEventKind::Created
    )));
}

#[test]
fn a_repair_belongs_to_its_member_and_operation() {
    let current = failed();
    let own = proposed(&current);
    let member = || Ok("member".to_owned());
    let admitted = |lease: &ActiveOpLease| {
        claim_is_admitted(&current, lease, LAUNCH, &FAILED_TO_PROVISIONING, member)
    };
    assert!(matches!(admitted(&own), Ok(true)));
    let mut foreign = own.clone();
    foreign.owner_member = "stranger".into();
    assert!(matches!(admitted(&foreign), Ok(false)));
    let mut other = own.clone();
    other.op_id = "other".into();
    assert!(matches!(admitted(&other), Ok(false)));
    // Another event is refused before the member is read.
    let silent = SandboxEventKind::StatusChanged {
        from: SandboxStatus::Failed,
        to: SandboxStatus::Retiring,
    };
    for event in [&silent, &SandboxEventKind::Created] {
        let unread = || panic!("no member is read");
        assert!(matches!(
            claim_is_admitted(&current, &own, LAUNCH, event, unread),
            Ok(false)
        ));
    }
    let unrouted = || Err(SandboxStoreError::Unavailable("no routing".into()));
    assert!(matches!(
        claim_is_admitted(&current, &own, LAUNCH, &FAILED_TO_PROVISIONING, unrouted),
        Err(SandboxStoreError::Unavailable(_))
    ));
}

#[test]
fn a_repair_changes_nothing_else() {
    let current = failed();
    let (next, lease) = (repaired(&current), proposed(&current));
    assert!(repairs_exactly(&current, &next, LAUNCH, AT, &lease));
    let mut edited = next.clone();
    edited.credential.key_generation = 1;
    assert!(!repairs_exactly(&current, &edited, LAUNCH, AT, &lease));
    assert!(!repairs_exactly(&current, &next, "another", AT, &lease));
    let mut foreign = current;
    foreign.failure = None;
    assert!(!repairs_exactly(&foreign, &next, LAUNCH, AT, &lease));
}

#[test]
fn a_repair_writes_its_operation() {
    let current = failed();
    let (next, lease) = (repaired(&current), proposed(&current));
    let fields = repair_fields(&doc! {"owner_epoch": 7_i64}, &current, &next, &lease).unwrap();
    assert_eq!(
        fields.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "op_lease",
            "shard_id",
            "owner_epoch",
            "runtime_generation",
            "op_quiescence_target",
            "op_attempt"
        ]
    );
    assert_eq!(
        fields.get_document("op_lease").unwrap(),
        &serialize_to_document(&lease).unwrap()
    );
    assert_eq!(fields.get_i64("owner_epoch").unwrap(), 8);
    assert_eq!(fields.get_i64("runtime_generation").unwrap(), 1);
    assert_eq!(fields.get_i64("op_attempt").unwrap(), 0);
    let shard = layer2_core::sandbox_shard_id(next.id.as_str());
    assert_eq!(fields.get_i32("shard_id").unwrap(), i32::from(shard));
    let mut homeless = current;
    homeless.lifecycle.home = None;
    assert!(conflicts(repair_fields(&doc! {}, &homeless, &next, &lease)));
}

#[test]
fn a_repair_names_its_failed_row() {
    let current = failed();
    let (next, lease) = (repaired(&current), proposed(&current));
    let saved = doc! {"revision": 1_i64};
    let filter = |row: &Document| {
        let filter = repaired_row_filter(row, &current, &next, &lease, &saved).unwrap();
        format!("{filter:?}")
    };
    let stored = filter(&doc! {"op_lease": {"op_fence": 3_i64}, "owner_epoch": 7_i64});
    let empty = filter(&doc! {});
    assert_ne!(stored, empty);
    let until = lease.lease_until_ms.to_string();
    for part in ["revision", "failed", "$$NOW", until.as_str()] {
        assert!(stored.contains(part) && empty.contains(part), "{part}");
    }
}
