//! The authority of an accepted capacity recovery comes only from its recorded result.
use super::adoption_store::PeerLog;
use super::agent_log_legacy_proof::agent_at;
use super::mongo_peer::{found, Peer};
use super::recovery_authority::{granted, rows, Answer, Collections, ORDER};
use cma_core_store::{
    agent_capacity_recovery::{
        accepted_authority::{rules::*, *},
        accepted_owner::RecoveryOwner,
        authority::RecoveryStore,
        COLLECTION,
    },
    agent_log_segments::TransactionLogError,
};
use layer2_core::{
    ids::SubjectId,
    resource_access::{
        OrganizationOwnershipEvidence, ResourceAccessSnapshot, ResourceAccessStoreError,
        ResourceActor, ResourceOwner, ResourceTarget,
    },
    sandbox::{
        agent_capacity_recovery::{ports::RecoveryError, state::RecoveryRequest},
        store::SandboxStoreError,
    },
};
use std::sync::atomic::AtomicUsize;

const REQUESTED: &str = "2026-11-11T00:00:00Z";

#[test]
fn each_owner_keeps_its_kind() {
    let subject = SubjectId("one".into());
    let person = ResourceOwner::Person { subject };
    assert!(matches!(
        recovery_owner(&person),
        RecoveryOwner::Person("one")
    ));
    let subject = SubjectId("other".into());
    let organization = ResourceOwner::Organization { subject };
    assert!(matches!(
        recovery_owner(&organization),
        RecoveryOwner::Organization("other")
    ));
}

#[test]
fn only_a_recorded_result_is_handed_on() {
    assert_eq!(recorded_result(Some(7)), Ok(7));
    assert_eq!(recorded_result(None::<u8>), Err(Unrecorded));
}

fn request() -> RecoveryRequest {
    let agent = agent_at(1);
    RecoveryRequest {
        agent_id: agent.id,
        creation_key: agent.creation_key,
        creation_fingerprint: agent.creation_fingerprint,
        failure_seq: 7,
        requested_at: REQUESTED.into(),
    }
}

fn conflict(answer: &Result<(), TransactionLogError>) -> bool {
    matches!(
        answer,
        Err(TransactionLogError::Domain(SandboxStoreError::Conflict))
    )
}

#[test]
fn only_the_original_person_and_creation_are_accepted() {
    assert!(personal(&granted(), &request()).is_ok());

    type Change = fn(&mut ResourceAccessSnapshot, &mut RecoveryRequest);
    let changes: [(&str, Change); 5] = [
        ("no Agent", |snapshot, _| snapshot.lineage.agent = None),
        ("another Agent", |_, request| {
            request.agent_id = layer2_core::ids::AgentId("agt_other".into())
        }),
        ("another key", |_, request| request.creation_key.push('x')),
        ("another fingerprint", |_, request| {
            request.creation_fingerprint = "e".repeat(64)
        }),
        ("an organization", |snapshot, _| {
            let subject = snapshot.lineage.sandbox.owner.clone();
            let policy = snapshot.policy.as_mut().unwrap();
            policy.organization_evidence = Some(OrganizationOwnershipEvidence {
                issuer: "issuer".into(),
                organization: subject.clone(),
                admitted_by: ResourceActor::Human {
                    subject: subject.clone(),
                },
                verified_at: REQUESTED.into(),
            });
            policy.owner = ResourceOwner::Organization { subject };
            snapshot.shares.clear();
            let target = ResourceTarget::Agent {
                agent_id: agent_at(1).id,
            };
            assert!(snapshot.scope(&target).is_ok(), "the scope itself is valid");
        }),
    ];
    for (case, change) in changes {
        let (mut snapshot, mut request) = (granted(), request());
        change(&mut snapshot, &mut request);
        assert!(conflict(&personal(&snapshot, &request)), "{case}");
    }
}

#[test]
fn an_accepted_authority_serves_only_its_own_request() {
    assert!(bound_request(&request(), &request()).is_ok());
    type Change = fn(&mut RecoveryRequest);
    let changes: [(&str, Change); 5] = [
        ("Agent", |request| request.agent_id.0.push('x')),
        ("key", |request| request.creation_key.push('x')),
        ("fingerprint", |request| {
            request.creation_fingerprint = "e".repeat(64)
        }),
        ("failure", |request| request.failure_seq += 1),
        ("time", |request| {
            request.requested_at = "2026-11-11T00:01:00Z".into()
        }),
    ];
    for (case, change) in changes {
        let mut other = request();
        change(&mut other);
        assert!(conflict(&bound_request(&request(), &other)), "{case}");
    }
}

/// The refusal of one request, how often the access was read, and the commands of the attempt.
async fn refused(
    snapshot: Result<ResourceAccessSnapshot, ResourceAccessStoreError>,
    change: impl Fn(&mut RecoveryRequest),
) -> (RecoveryError, usize, Vec<String>) {
    let rows = rows();
    let peer = Peer::start(move |command| {
        let collection = command.get_str("find").ok()?;
        let id = command.get_document("filter").unwrap().get_str("_id").ok();
        let matching = rows
            .iter()
            .filter(|(name, key, _)| *name == collection && Some(key.as_str()) == id);
        found(command, matching.map(|(_, _, row)| row.clone()).collect())
    })
    .await;
    let (log, core, collections) = (PeerLog::new(&peer), peer.store(), Collections::new(&peer));
    let store = RecoveryStore {
        log: &log,
        core: &core,
        lineage: collections.records(),
    };
    let access = Answer {
        snapshot,
        asked: AtomicUsize::new(0),
    };
    let mut request = request();
    change(&mut request);
    let answer = authorize(&store, &access, &request).await;
    let refusal = answer.err().expect("nothing was recorded for this request");
    let steps = peer.sent().into_iter().map(|command| {
        let name = command.keys().next().unwrap().clone();
        command.get_str("find").map_or(name, str::to_owned)
    });
    (refusal, access.asked.into_inner(), steps.collect())
}

#[tokio::test]
async fn only_a_recorded_result_gives_the_authority() {
    let (refusal, asked, steps) = refused(Ok(granted()), |request| request.failure_seq = 1).await;
    assert_eq!((refusal, asked), (RecoveryError::InvalidEvidence, 0));
    assert!(steps.is_empty(), "{steps:?}");

    let unreadable = Err(ResourceAccessStoreError::Corrupt);
    let (refusal, asked, steps) = refused(unreadable, |_| {}).await;
    assert_eq!((refusal, asked), (RecoveryError::Unavailable, 1));
    assert!(steps.is_empty(), "{steps:?}");

    let foreign = |request: &mut RecoveryRequest| request.creation_key.push('x');
    let (refusal, asked, steps) = refused(Ok(granted()), foreign).await;
    assert_eq!((refusal, asked), (RecoveryError::Conflict, 1));
    assert!(steps.is_empty(), "{steps:?}");

    let mut changed = granted();
    changed.lineage.sandbox.revision += 1;
    let (refusal, _, steps) = refused(Ok(changed), |_| {}).await;
    assert_eq!(refusal, RecoveryError::Conflict);
    assert_eq!(steps[..7], ORDER);
    assert_eq!(steps[7..], ["abortTransaction"]);

    let (refusal, _, steps) = refused(Ok(granted()), |_| {}).await;
    assert_eq!(refusal, RecoveryError::Conflict);
    assert_eq!(steps[..7], ORDER);
    assert_eq!(steps[7..], [COLLECTION, "abortTransaction"]);
}
