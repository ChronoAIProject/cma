//! A Sandbox control is proved again by the rows that its transaction reads.
use super::{control_records::queued_pause, mongo_peer::Peer, pending_adoption::sandbox};
use cma_core_store::sandbox_control_storage::authority::{
    prove,
    rules::{control_authority, ControlAuthority},
    ControlProof, ResourceSteps,
};
use futures_util::future::BoxFuture;
use layer2_core::{
    resource_access::{ResourceAccessSnapshot, ResourceLineage, ResourceTarget},
    sandbox::{
        control::{SandboxControlEnvelope, SandboxControlError},
        Sandbox,
    },
};
use mongodb::ClientSession;
use std::sync::Mutex;

/// An authorization of one request for the rows at one revision.
struct Granted {
    envelope: SandboxControlEnvelope,
    revision: u64,
}

/// The stored rows, their answers and every step that was asked of them.
struct Rows {
    sandbox: Sandbox,
    read: Result<(), SandboxControlError>,
    hold: Result<(), SandboxControlError>,
    steps: Mutex<Vec<String>>,
}

fn read<'a>(
    rows: &'a Rows,
    target: &'a ResourceTarget,
    _: &'a mut ClientSession,
) -> BoxFuture<'a, Result<ResourceAccessSnapshot, SandboxControlError>> {
    let ResourceTarget::Sandbox { sandbox_id } = target else {
        panic!("a Sandbox control names its Sandbox");
    };
    rows.steps
        .lock()
        .unwrap()
        .push(format!("read {}", sandbox_id.as_str()));
    let answer = rows.read.clone().map(|()| ResourceAccessSnapshot {
        lineage: ResourceLineage {
            sandbox: rows.sandbox.clone(),
            workspace: None,
            worktree: None,
            agent: None,
        },
        policy: None,
        shares: Vec::new(),
    });
    Box::pin(async move { answer })
}

fn hold<'a>(
    rows: &'a Rows,
    resource: &'a ResourceAccessSnapshot,
    _: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), SandboxControlError>> {
    let revision = resource.lineage.sandbox.revision;
    rows.steps.lock().unwrap().push(format!("hold {revision}"));
    let answer = rows.hold.clone();
    Box::pin(async move { answer })
}

#[test]
fn a_control_is_proved_only_by_its_current_rows() {
    let cases = [
        (true, None, ControlAuthority::Unread),
        (true, Some(true), ControlAuthority::Proved),
        (true, Some(false), ControlAuthority::Refused),
        (false, None, ControlAuthority::Refused),
        (false, Some(true), ControlAuthority::Refused),
        (false, Some(false), ControlAuthority::Refused),
    ];
    for (same_request, permitted, proved) in cases {
        assert_eq!(control_authority(same_request, permitted), proved);
    }
}

#[tokio::test]
async fn a_refused_control_reads_and_holds_nothing_further() {
    let peer = Peer::start(|_| None).await;
    let record = queued_pause();
    let current = sandbox();
    let id = record.envelope.sandbox_id.as_str();
    let both = vec![format!("read {id}"), format!("hold {}", current.revision)];
    let first = both[..1].to_vec();
    let mut another = record.envelope.clone();
    another.expected_revision += 1;
    let conflict = SandboxControlError::Conflict;
    let failure = SandboxControlError::Corrupt;
    let same = &record.envelope;
    let stale = current.revision + 1;
    let cases = [
        (same, current.revision, Ok(()), Ok(()), Ok(()), both.clone()),
        (
            same,
            stale,
            Ok(()),
            Ok(()),
            Err(conflict.clone()),
            first.clone(),
        ),
        (
            &another,
            current.revision,
            Ok(()),
            Ok(()),
            Err(conflict),
            vec![],
        ),
        (
            same,
            current.revision,
            Err(failure.clone()),
            Ok(()),
            Err(failure.clone()),
            first,
        ),
        (
            same,
            current.revision,
            Ok(()),
            Err(failure.clone()),
            Err(failure),
            both,
        ),
    ];
    for (envelope, revision, read_answer, hold_answer, expected, steps) in cases {
        let granted = Granted {
            envelope: envelope.clone(),
            revision,
        };
        let rows = Rows {
            sandbox: current.clone(),
            read: read_answer,
            hold: hold_answer,
            steps: Mutex::default(),
        };
        let proof = ControlProof {
            authorization: &granted,
            request: |granted: &Granted| &granted.envelope,
            permits: |granted, resource| granted.revision == resource.lineage.sandbox.revision,
        };
        let asked = ResourceSteps { read, fence: hold };
        let mut session = peer.client.start_session().await.unwrap();
        let answer = prove(&rows, &record, proof, asked, &mut session).await;
        assert_eq!(answer, expected.map(|()| current.clone()));
        assert_eq!(rows.steps.into_inner().unwrap(), steps);
    }
}
