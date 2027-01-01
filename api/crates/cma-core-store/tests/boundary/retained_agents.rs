use super::retained_decisions::agent;
use cma_core_store::agent_log_segments::publication::{request_digest, result_digest};
use cma_core_store::agent_log_segments::writer_plan::AppendCapacity;
use cma_core_store::guarded::{FenceCheck, PreemptionOutcome, TransitionOutcome};
use cma_core_store::retained_revive_agents::RetainedAgentPublication;
use cma_core_store::sandbox_storage::agent_operation::hydrate;
use cma_core_store::sandbox_storage::agent_records::agent_replacement_fields;
use cma_core_store::sandbox_transactions::retained_agents::attachment::attachment_filter;
use cma_core_store::sandbox_transactions::retained_agents::rules::*;
use cma_core_store::sandbox_transactions::retained_agents::{
    agent_write, child_of, fenced_agent, leaseless_agent_id, parking_publication,
    paused_agent_successor, publication_kind, segmented_agent, AgentChange, LogAppend,
};
use cma_core_store::sandbox_transactions::ApplyError;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{SandboxLifecycleAgentMutation, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentLogKind, AgentStatus};
use mongodb::bson::{deserialize_from_bson, doc, serialize_to_document, Bson, Document};

const AT: &str = "2027-01-01T00:00:00Z";

fn operation(kind: MajorOpKind, id: &str) -> ActiveOpLease {
    ActiveOpLease::successor(None, id.into(), kind, "member".into(), 1_000).unwrap()
}

fn read(row: &Document) -> Result<Agent, SandboxStoreError> {
    let mut agent = deserialize_from_bson(row["record"].clone()).unwrap();
    hydrate(row, &mut agent)?;
    Ok(agent)
}

/// A paused Agent under the seventh fence, as its Pause left it.
fn parked() -> (Agent, Document) {
    let mut paused = agent();
    paused.status = AgentStatus::Paused;
    let mut row = agent_replacement_fields(&paused).unwrap();
    let mut lease = operation(MajorOpKind::PauseSandbox, "pause");
    lease.op_fence = 7;
    row.insert("_id", paused.id.as_str());
    row.insert("op_lease", serialize_to_document(&lease).unwrap());
    (read(&row).unwrap(), row)
}

fn becomes(current: &Agent, status: AgentStatus) -> SandboxLifecycleAgentMutation {
    let mut next = current.clone();
    next.status = status;
    next.revision += 1;
    next.conversation.last_seq += 1;
    SandboxLifecycleAgentMutation {
        expected_revision: current.revision,
        agent: next,
        logs: vec![AgentLogKind::StatusChanged {
            from: current.status,
            to: status,
        }],
    }
}

fn appended() -> LogAppend {
    LogAppend {
        integrity: doc! {"head": 1},
        documents: Vec::new(),
    }
}

fn conflicts<T>(result: Result<T, ApplyError>) -> bool {
    matches!(result, Err(ApplyError::Domain(SandboxStoreError::Conflict)))
}

fn is_corrupt<T>(result: Result<T, ApplyError>) -> bool {
    matches!(
        result,
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
    )
}

#[test]
fn a_change_applies_only_to_the_agent_that_was_read() {
    let same = |left: &u8, right: &u8| left == right;
    assert!(agent_is_unchanged(&1, &1, 4, 4, same));
    assert!(!agent_is_unchanged(&1, &1, 3, 4, same));
    assert!(!agent_is_unchanged(&2, &1, 4, 4, same));

    let (current, row) = parked();
    let pause = operation(MajorOpKind::PauseSandbox, "pause");
    let publish = |current: &Agent, change: &SandboxLifecycleAgentMutation| {
        let agent = AgentChange {
            current,
            change,
            at: AT,
        };
        let publication = RetainedAgentPublication::PauseCancellation;
        segmented_agent(&row, &pause, agent, publication, read).map(|_| ())
    };
    let change = becomes(&current, AgentStatus::Ready);
    publish(&current, &change).unwrap();
    let mut late = change.clone();
    late.expected_revision += 1;
    let mut other = current.clone();
    other.creation_key = "other".into();
    assert!(conflicts(publish(&current, &late)));
    assert!(conflicts(publish(&other, &change)));
}

#[test]
fn only_an_admission_starts_without_a_fence() {
    use AgentPublicationKind::*;
    for kind in [PauseAdmission, UpdateAdmission] {
        for fence in [None, Some(-1), Some(0), Some(1)] {
            assert!(publication_may_start(kind, fence));
        }
    }
    for kind in [PauseCancellation, Revive, UpdateTarget, UpdateRollback] {
        assert!(publication_may_start(kind, Some(1)));
        for fence in [None, Some(-1), Some(0)] {
            assert!(!publication_may_start(kind, fence));
        }
    }
}

#[test]
fn only_a_pause_and_an_update_park_agents() {
    use AgentPublicationKind::{PauseAdmission, UpdateAdmission};
    use MajorOpKind::*;
    assert_eq!(admission_publication(PauseSandbox), Some(PauseAdmission));
    assert_eq!(
        admission_publication(UpdateSandboxImage),
        Some(UpdateAdmission)
    );
    for kind in OTHER_KINDS {
        assert_eq!(admission_publication(kind), None);
    }
}

/// Every operation that parks no Agent.
const OTHER_KINDS: [MajorOpKind; 11] = [
    MajorOpKind::ClaimPreparedSandbox,
    MajorOpKind::ProvisionSandbox,
    MajorOpKind::CreateWorkspace,
    MajorOpKind::RemoveWorkspace,
    MajorOpKind::StartAgent,
    MajorOpKind::Turn,
    MajorOpKind::StopAgent,
    MajorOpKind::RestartAgent,
    MajorOpKind::DeleteAgent,
    MajorOpKind::ReviveSandbox,
    MajorOpKind::RetireSandbox,
];

#[test]
fn each_admission_parks_under_its_own_publication() {
    let pause = parking_publication(MajorOpKind::PauseSandbox);
    let update = parking_publication(MajorOpKind::UpdateSandboxImage);
    assert!(matches!(
        pause,
        Some(RetainedAgentPublication::PauseAdmission)
    ));
    assert!(matches!(
        update,
        Some(RetainedAgentPublication::UpdateAdmission)
    ));
    // The effect names the stored operation key of the parked Agent.
    assert_eq!(pause.unwrap().effect(), "pause.park_agent");
    assert_eq!(update.unwrap().effect(), "update.park_agent");
    for (kind, parked) in [
        (MajorOpKind::PauseSandbox, pause),
        (MajorOpKind::UpdateSandboxImage, update),
    ] {
        assert_eq!(
            parked.map(publication_kind),
            admission_publication(kind),
            "{kind:?}"
        );
    }
    for kind in OTHER_KINDS {
        assert!(parking_publication(kind).is_none(), "{kind:?}");
    }
}

#[test]
fn every_publication_has_its_own_effect_name() {
    use RetainedAgentPublication as Publication;
    let names = [
        (Publication::PauseAdmission, "pause.park_agent"),
        (Publication::PauseCancellation, "pause.restore_agent"),
        (Publication::UpdateAdmission, "update.park_agent"),
        (
            Publication::Revive(None, "op", None),
            "revive.publish_agent",
        ),
        (
            Publication::UpdateTarget(None, "op"),
            "update.publish_target_agent",
        ),
        (
            Publication::UpdateRollback(None, "op"),
            "update.publish_rollback_agent",
        ),
    ];
    for (index, (publication, name)) in names.into_iter().enumerate() {
        assert_eq!(publication.effect(), name);
        for (other, _) in names.into_iter().skip(index + 1) {
            assert_ne!(other.effect(), name);
        }
    }
}

#[test]
fn every_publication_meets_the_fence_check_under_its_own_tag() {
    use AgentPublicationKind as Kind;
    use RetainedAgentPublication as Publication;
    let attachment = doc! {"version": 1_i64};
    let attached = Some(&attachment);
    let (_, fenced) = parked();
    let pause = operation(MajorOpKind::PauseSandbox, "pause");
    for (publication, kind, parks) in [
        (Publication::PauseAdmission, Kind::PauseAdmission, true),
        (
            Publication::PauseCancellation,
            Kind::PauseCancellation,
            false,
        ),
        (Publication::UpdateAdmission, Kind::UpdateAdmission, true),
        (Publication::Revive(None, "op", None), Kind::Revive, false),
        (
            Publication::UpdateTarget(None, "op"),
            Kind::UpdateTarget,
            false,
        ),
        (
            Publication::UpdateRollback(None, "op"),
            Kind::UpdateRollback,
            false,
        ),
        (
            Publication::Revive(attached, "op", None),
            Kind::Revive,
            false,
        ),
        (
            Publication::UpdateTarget(attached, "op"),
            Kind::UpdateTarget,
            false,
        ),
        (
            Publication::UpdateRollback(attached, "op"),
            Kind::UpdateRollback,
            false,
        ),
    ] {
        assert_eq!(publication_kind(publication), kind);
        let publish = |row: &Document| {
            let current = read(row).unwrap();
            let change = becomes(&current, AgentStatus::Paused);
            let agent = AgentChange {
                current: &current,
                change: &change,
                at: AT,
            };
            segmented_agent(row, &pause, agent, publication, read).map(|_| ())
        };
        publish(&fenced).unwrap();
        let mut unfenced = fenced.clone();
        unfenced.remove("op_lease");
        let unfenced = publish(&unfenced);
        assert_eq!(unfenced.is_ok(), parks, "{kind:?}");
        assert_eq!(conflicts(unfenced), !parks, "{kind:?}");
    }
}

#[test]
fn a_publication_decides_the_attachment() {
    assert_eq!(attachment_change::<u8>(None), AttachmentChange::Keep);
    assert_eq!(attachment_change(Some(Some(1))), AttachmentChange::Set(1));
    assert_eq!(attachment_change::<u8>(Some(None)), AttachmentChange::Clear);
}

#[test]
fn a_settlement_is_bound_to_the_lease_that_was_read() {
    assert_eq!(settled_lease(None::<&u8>, Some(1)), SettledLease::Open);
    assert_eq!(settled_lease(None::<&u8>, None::<u8>), SettledLease::Open);
    assert_eq!(settled_lease(Some(&0), Some(1)), SettledLease::Exact(1));
    assert_eq!(settled_lease(Some(&0), None::<u8>), SettledLease::Missing);
}

#[test]
fn segments_are_published_in_the_scope() {
    assert!(!publishes_after_scope(Some(("incarnation", 1))));
    assert!(publishes_after_scope(None::<(&str, i64)>));
}

#[test]
fn a_child_is_fenced_only_at_its_planned_fence() {
    assert!(child_was_fenced(PreemptionOutcome::Applied { fence: 7 }, 7));
    for written in [
        PreemptionOutcome::Applied { fence: 6 },
        PreemptionOutcome::Applied { fence: 8 },
        PreemptionOutcome::StaleFence,
        PreemptionOutcome::Superseded,
    ] {
        assert!(!child_was_fenced(written, 7));
    }
}

#[test]
fn only_an_applied_write_goes_on() {
    assert!(agent_write_applied(TransitionOutcome::Applied));
    assert!(!agent_write_applied(TransitionOutcome::StaleFence));
    assert!(!agent_write_applied(TransitionOutcome::Superseded));
}

#[test]
fn exactly_one_agent_loses_its_attachment() {
    assert_eq!(attachment_write(1), Some(TransitionOutcome::Applied));
    for matched in [0, 2, u64::MAX] {
        assert_eq!(attachment_write(matched), None);
    }
}

#[test]
fn a_missed_write_names_its_fence() {
    use TransitionOutcome::*;
    assert_eq!(attachment_miss(FenceCheck::StaleFence), StaleFence);
    assert_eq!(attachment_miss(FenceCheck::Current), Superseded);
    assert_eq!(attachment_miss(FenceCheck::Superseded), Superseded);
}

#[test]
fn only_the_published_agent_loses_its_attachment() {
    let (mut after, _) = parked();
    let filter = attachment_filter(&after, 7).unwrap();
    assert_eq!(filter.get_str("_id").unwrap(), after.id.as_str());
    assert_eq!(filter.get_i64("op_lease.op_fence").unwrap(), 7);
    let identity = doc! {
        "sandbox_id": after.sandbox_id.as_str(),
        "owner": after.owner.as_str(),
        "revision": 5_i64,
    };
    let guards = filter.get_array("$and").unwrap();
    assert!(guards.contains(&Bson::Document(doc! {"status": "paused"})));
    assert!(guards.contains(&Bson::Document(identity)));
    assert!(is_corrupt(attachment_filter(&after, u64::MAX)));
    after.revision = u64::MAX;
    assert!(is_corrupt(attachment_filter(&after, 7)));
}

#[test]
fn a_segmented_agent_is_published_from_the_row_that_was_read() {
    let (current, row) = parked();
    let change = becomes(&current, AgentStatus::Ready);
    let next = &change.agent;
    let agent = AgentChange {
        current: &current,
        change: &change,
        at: AT,
    };
    let revive = operation(MajorOpKind::ReviveSandbox, "revive");
    let pause = current.operation_lease();
    let attachment = doc! {"version": 1_i64};
    let publish =
        |row: &Document, publication| segmented_agent(row, &revive, agent, publication, read);

    let attached = RetainedAgentPublication::Revive(Some(&attachment), "revive", pause);
    let ready = publish(&row, attached).unwrap();
    let mut filter = doc! {
        "_id": current.id.as_str(),
        "sandbox_id": current.sandbox_id.as_str(),
        "owner": current.owner.as_str(),
        "op_lease.op_fence": 7_i64,
        "revision": 5_i64,
        "status": "paused",
    };
    let unbound = filter.clone();
    filter.insert("op_lease", row["op_lease"].clone());
    assert_eq!(ready.filter, filter);
    assert_eq!(
        ready.fields.get_document("runtime_attachment").unwrap(),
        &attachment
    );
    let settled =
        doc! {"operation_id": "pause", "op_fence": 7_i64, "observation_generation": 6_i64};
    assert_eq!(
        ready
            .fields
            .get_document("agent_settled_operation")
            .unwrap(),
        &settled
    );
    assert!(matches!(ready.capacity, AppendCapacity::StopOrFailure));
    assert_eq!((ready.logs.len(), ready.logs[0].seq), (1, 1));
    assert_eq!(ready.operation.appended_at, AT);
    let keys = revive.effect_keys(current.id.as_str());
    let key = keys
        .supervisor_operation_key("revive.publish_agent")
        .to_string();
    assert_eq!(ready.operation.key, key);
    let fingerprint = request_digest(&(&current, next, &ready.logs, Some(&attachment)));
    assert_eq!(ready.operation.fingerprint, fingerprint.unwrap());
    let result = result_digest(&(next, Some(&attachment))).unwrap();
    assert_eq!(ready.result_digest, result);

    let detached = publish(
        &row,
        RetainedAgentPublication::Revive(None, "revive", pause),
    )
    .unwrap();
    assert_eq!(detached.filter, unbound);
    for field in ["runtime_attachment", "agent_settled_operation"] {
        assert!(!detached.fields.contains_key(field));
    }
    let result = result_digest(&(next, None::<&Document>)).unwrap();
    assert_eq!(detached.result_digest, result);

    let restored = publish(&row, RetainedAgentPublication::PauseCancellation).unwrap();
    let fingerprint = request_digest(&(&current, next, &restored.logs)).unwrap();
    assert_eq!(restored.operation.fingerprint, fingerprint);
    assert_eq!(restored.result_digest, result_digest(next).unwrap());
}

#[test]
fn an_agent_without_a_fence_can_only_be_parked() {
    let (_, mut row) = parked();
    row.remove("op_lease");
    let current = read(&row).unwrap();
    let change = becomes(&current, AgentStatus::Ready);
    let agent = AgentChange {
        current: &current,
        change: &change,
        at: AT,
    };
    let pause = operation(MajorOpKind::PauseSandbox, "pause");
    let publish = |publication| segmented_agent(&row, &pause, agent, publication, read);
    let parked = publish(RetainedAgentPublication::PauseAdmission).unwrap();
    assert_eq!(parked.filter.get("op_lease.op_fence"), Some(&Bson::Null));
    assert!(conflicts(publish(
        RetainedAgentPublication::PauseCancellation
    )));
}

#[test]
fn an_agent_without_segments_keeps_its_guards() {
    let (current, mut row) = parked();
    let change = becomes(&current, AgentStatus::Ready);
    let agent = AgentChange {
        current: &current,
        change: &change,
        at: AT,
    };
    let restored = agent_write(
        &row,
        agent,
        RetainedAgentPublication::PauseCancellation,
        |logs| {
            assert_eq!((logs.len(), logs[0].seq), (1, 1));
            Ok(appended())
        },
    )
    .unwrap();
    assert!(restored.predicate.is_empty());
    assert!(!restored.update.contains_key("$unset"));
    let fields = restored.update.get_document("$set").unwrap();
    assert_eq!(fields.get_i64("last_seq").unwrap(), 1);
    let integrity = fields.get_document("agent_log_integrity_v1").unwrap();
    assert_eq!(integrity, &doc! {"head": 1});

    let attachment = doc! {"version": 1_i64};
    let pause = current.operation_lease();
    let attached = RetainedAgentPublication::Revive(Some(&attachment), "revive", pause);
    let ready = agent_write(&row, agent, attached, |_| Ok(appended())).unwrap();
    let guard = doc! {"op_lease": row["op_lease"].clone(), "revision": 5_i64};
    assert_eq!(ready.predicate, guard);
    let fields = ready.update.get_document("$set").unwrap();
    assert_eq!(
        fields.get_document("runtime_attachment").unwrap(),
        &attachment
    );
    assert!(fields.contains_key("agent_settled_operation"));

    let detached = RetainedAgentPublication::Revive(None, "revive", pause);
    let ended = agent_write(&row, agent, detached, |_| Ok(appended())).unwrap();
    let removed = ended.update.get_document("$unset").unwrap();
    assert_eq!(removed, &doc! {"runtime_attachment": ""});

    let refused = agent_write(&row, agent, attached, |_| Err(SandboxStoreError::Conflict));
    assert!(conflicts(refused));
    row.remove("op_lease");
    let unbound = agent_write(&row, agent, attached, |_| Ok(appended()));
    assert!(conflicts(unbound));
}

#[test]
fn a_child_takes_the_next_fence_of_its_parent() {
    let parent = operation(MajorOpKind::PauseSandbox, "parent");
    let (_, stored) = parked();
    let next = |lease: Bson| paused_agent_successor(&doc! {"op_lease": lease}, &parent);
    let first = paused_agent_successor(&doc! {}, &parent).unwrap();
    assert_eq!(first.op_fence, 1);
    assert_eq!(next(Bson::Null).unwrap(), first);
    let follower = next(stored["op_lease"].clone()).unwrap();
    for fence in [Bson::Int32(7), Bson::Int64(7)] {
        let settled = next(Bson::Document(doc! {"op_fence": fence})).unwrap();
        assert_eq!((settled.op_fence, settled.op_id.as_str()), (8, "parent"));
    }
    assert_eq!(follower.op_fence, 8);
    assert_eq!(follower.op_kind, parent.op_kind);
    assert_eq!(follower.deadline_at_ms, parent.deadline_at_ms);

    let last = Bson::Document(doc! {"op_fence": i64::MAX});
    assert!(conflicts(next(last)));
    for broken in [
        Bson::Int64(7),
        Bson::Document(doc! {}),
        Bson::Document(doc! {"op_fence": 0}),
        Bson::Document(doc! {"op_fence": "7"}),
        Bson::Document(doc! {"op_fence": 7, "op_id": "pause"}),
    ] {
        assert!(is_corrupt(next(broken)));
    }
    let mut early = parent.clone();
    early.deadline_at_ms = i64::MIN;
    assert!(conflicts(child_of(&early, None)));
}

#[test]
fn an_agent_without_segments_is_published_under_its_new_fence() {
    let (current, row) = parked();
    let parent = operation(MajorOpKind::UpdateSandboxImage, "update");
    let child = paused_agent_successor(&row, &parent).unwrap();
    let (fenced, agent) = fenced_agent(&row, &current, &child).unwrap();
    let lease = fenced.get_document("op_lease").unwrap();
    assert_eq!(lease.get_i64("op_fence").unwrap(), 8);
    assert_eq!(lease.get_str("op_id").unwrap(), "update");
    assert_eq!(agent.operation_lease(), Some(&child));
    assert_eq!(read(&fenced).unwrap(), agent);
    let mut unstorable = child.clone();
    unstorable.op_fence = u64::MAX;
    assert!(is_corrupt(fenced_agent(&row, &current, &unstorable)));
}

#[test]
fn an_agent_without_a_lease_belongs_to_the_owner() {
    assert!(leaseless_agent_is_owned(Some("owner"), "owner"));
    assert!(!leaseless_agent_is_owned(Some("other"), "owner"));
    assert!(!leaseless_agent_is_owned(None, "owner"));

    let owner = agent().owner;
    let row = doc! {"_id": "agt_fixture", "owner": "owner"};
    assert_eq!(leaseless_agent_id(&row, &owner).unwrap(), "agt_fixture");
    for refused in [
        doc! {"_id": "agt_fixture", "owner": "other"},
        doc! {"_id": "agt_fixture", "owner": 1},
        doc! {"_id": "agt_fixture"},
        doc! {},
    ] {
        assert!(conflicts(leaseless_agent_id(&refused, &owner)));
    }
    let unnamed = doc! {"owner": "owner"};
    assert!(is_corrupt(leaseless_agent_id(&unnamed, &owner)));
}

#[test]
fn too_many_agents_are_refused_as_a_whole() {
    assert_eq!(leaseless_agents(0, 2), LeaselessAgents::Empty);
    assert_eq!(leaseless_agents(1, 2), LeaselessAgents::Fence);
    assert_eq!(leaseless_agents(2, 2), LeaselessAgents::Fence);
    assert_eq!(leaseless_agents(3, 2), LeaselessAgents::TooMany);
    assert_eq!(leaseless_agents(0, 0), LeaselessAgents::Empty);
    assert_eq!(leaseless_agents(1, 0), LeaselessAgents::TooMany);
}

#[test]
fn only_a_stored_lease_names_the_fence_of_a_child() {
    use cma_core_store::sandbox_transactions::retained_agents::child_fence;

    for (kind, value) in super::bson_values::every_value() {
        let row = doc! {"op_lease": {"op_fence": value.clone()}};
        assert_eq!(child_fence(&row), Some(&value), "{kind}");
        // The sample document has no fence. Every other type is no lease.
        assert_eq!(child_fence(&doc! {"op_lease": value}), None, "{kind}");
    }
    assert_eq!(child_fence(&doc! {}), None);
    assert_eq!(child_fence(&doc! {"op_lease": {}}), None);
}
