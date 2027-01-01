//! The admission of new capacity recovery work.
use super::adoption_store::PeerLog;
use super::credit_check::funded;
use super::mongo_peer::{found, Peer};
use super::recovery_authority::{authorized, granted, rows, stored_agent, Collections, ORDER};
use super::recovery_carrier_fixture::work;
use cma_core_store::{
    agent_capacity_recovery::{
        admission::{admission_operation, persist_admission, AdmissionRequest},
        authority::RecoveryStore,
        commit_result::RecoveryCommit,
        preparation::{prepare, rules::*},
        transactions::admit_recovery,
    },
    agent_log_segments::{
        transaction_scope::TransactionScope,
        writer_admission::{Admission, AdmissionKind},
        writer_gate::{GateName, GateProof},
    },
    credit_standing::ParentCredit,
};
use layer2_core::{
    resource_access::{AccessDecision, ResourceCapability},
    sandbox::agent_capacity_recovery::{
        ports::RecoveryError, service::CapacityRecoveryFeatures, state::RecoveryRequest,
    },
};
use mongodb::bson::spec::BinarySubtype;

const NOW: &str = "2026-11-11T00:00:00Z";

#[test]
fn an_earlier_admission_stays_unresolved() {
    let cases = [
        (
            RecoveryCommit::Recorded(Some(7)),
            RecoveryCommit::Recorded(7),
        ),
        (RecoveryCommit::Recorded(None), RecoveryCommit::Unknown),
        (RecoveryCommit::Unknown, RecoveryCommit::Unknown),
        (RecoveryCommit::KnownAbort, RecoveryCommit::KnownAbort),
    ];
    for (commit, fresh) in cases {
        assert_eq!(fresh_admission(commit), fresh);
    }
}

#[test]
fn only_a_legacy_log_is_staged() {
    assert_eq!(staging_permit(true, Some(7)), Ok(Some(7)));
    assert_eq!(staging_permit(true, None::<u8>), Err(NoSlot));
    assert_eq!(staging_permit(false, Some(7)), Ok(None));
    assert_eq!(staging_permit(false, None::<u8>), Ok(None));
}

#[test]
fn a_publication_is_named_by_the_original_request() {
    let work = work();
    let identity = work.admission_identity().unwrap();
    let operation = admission_operation(&work).unwrap();
    assert_eq!(operation.key, identity.key);
    assert_eq!(operation.fingerprint.subtype, BinarySubtype::Generic);
    assert_eq!(operation.fingerprint.bytes, identity.fingerprint);
    assert_eq!(operation.appended_at, work.request.requested_at);

    let mut later = work.clone();
    later.request.failure_seq += 1;
    let later = admission_operation(&later).unwrap();
    assert_ne!(
        (later.key, later.fingerprint),
        (operation.key, operation.fingerprint)
    );
    let mut foreign = work.clone();
    foreign.request.failure_seq = 1;
    assert!(admission_operation(&foreign).is_err());
}

fn request() -> RecoveryRequest {
    let agent = stored_agent();
    RecoveryRequest {
        agent_id: agent.id,
        creation_key: agent.creation_key,
        creation_fingerprint: agent.creation_fingerprint,
        failure_seq: 7,
        requested_at: NOW.into(),
    }
}

fn admission() -> Admission {
    let operation = admission_operation(&work()).unwrap();
    let gate = |name| GateProof { name, revision: 11 };
    Admission {
        id: "admission".into(),
        format_version: 1,
        agent_id: stored_agent().id.0,
        incarnation: "incarnation".into(),
        owner: "owner".into(),
        publication_key: operation.key,
        fingerprint: operation.fingerprint,
        appended_at: operation.appended_at,
        expected_agent_revision: 1,
        expected_seq: 1,
        admitted_at: NOW.into(),
        kind: AdmissionKind::CapacityRecovery,
        writer_gate: gate(GateName::Segments),
        recovery_gate: Some(gate(GateName::CapacityRecovery)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Call {
    Persist,
    Prepare,
    Admit,
}

/// Whether one call was refused, and its commands: the collection of a read, else the command itself.
async fn refused(
    call: Call,
    operates: bool,
    enabled: bool,
) -> (Option<RecoveryError>, Vec<String>) {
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
        log: log.logs(),
        core: &core,
        lineage: collections.records(),
    };
    let mut authorized = authorized(granted()).await;
    if !operates {
        authorized.decision = AccessDecision::guild_launch(ResourceCapability::Interact);
    }
    let (request, admission) = (request(), admission());
    let input = AdmissionRequest {
        authorized: &authorized,
        request: &request,
        admission: &admission,
        bootstrap: None,
        checkpoint_digest: None,
        now: NOW,
        credit: ParentCredit {
            preflight: None,
            check: funded,
        },
    };
    let refusal = match call {
        Call::Persist => {
            let mut session = peer.client.start_session().await.unwrap();
            let mut scope = TransactionScope::start(&mut session).await.unwrap();
            let answer = persist_admission(&store, input, &mut scope).await;
            assert!(answer.is_err(), "the fixture has no failed turn");
            None
        }
        Call::Prepare => prepare(&store, &authorized, &request).await.err(),
        Call::Admit => {
            let features = CapacityRecoveryFeatures { enabled };
            admit_recovery(&store, input, features).await.err()
        }
    };
    let steps = peer.sent().into_iter().map(|command| {
        let name = command.keys().next().unwrap().clone();
        command.get_str("find").map_or(name, str::to_owned)
    });
    (refusal, steps.collect())
}

#[tokio::test]
async fn a_refused_source_admits_nothing() {
    for call in [Call::Persist, Call::Prepare, Call::Admit] {
        let (refusal, steps) = refused(call, true, true).await;
        assert_eq!(refusal.is_none(), call == Call::Persist, "{call:?}");
        assert_eq!(steps[..7], ORDER, "{call:?}");
        assert_eq!(steps[7], "agents", "{call:?}: the log is captured next");
        let ends = steps.iter().filter(|step| *step == "abortTransaction");
        assert_eq!(ends.count(), usize::from(call != Call::Persist), "{call:?}");
        for write in ["insert", "update", "delete", "commitTransaction"] {
            assert!(
                !steps.iter().any(|step| step == write),
                "{call:?}: {steps:?}"
            );
        }
    }
}

#[tokio::test]
async fn an_admission_needs_the_right_to_operate_and_the_open_switch() {
    let nothing: [&str; 0] = [];
    for call in [Call::Persist, Call::Prepare, Call::Admit] {
        let (_, steps) = refused(call, false, true).await;
        assert_eq!(steps, nothing, "{call:?}");
    }
    let (refusal, steps) = refused(Call::Admit, true, false).await;
    assert_eq!(refusal, Some(RecoveryError::Disabled));
    assert_eq!(steps, nothing);
}
