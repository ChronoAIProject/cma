//! The pinned Agents of a Sandbox are admitted by the transaction that publishes it.
use super::{agent_admission::request, agent_admission_integrity::creation, mongo_peer::Peer};
use cma_core_store::{
    agent_admission::{
        records::AdmissionReceipt,
        roster::{publish, rules::*, RosterSteps},
    },
    agent_admission_errors::ApplyError as AdmissionError,
    agent_log_segments::transaction_scope::TransactionScope,
    sandbox_transactions::ApplyError,
};
use cma_operation_runner::fenced_timeout::Confirmed;
use layer2_core::sandbox::store::{AgentAdmission, SandboxStoreError};
use mongodb::error::Error;
use std::sync::Mutex;

/// The answer of the parent, and the names of the Agents in the order of their admission.
struct Body(Result<Confirmed<()>, &'static str>);
#[derive(Default)]
struct Admitted(Mutex<Vec<String>>);

fn pinned(keys: &[&str]) -> Vec<AgentAdmission> {
    let admissions = keys.iter().map(|key| AgentAdmission {
        creation_key: (*key).into(),
        ..request()
    });
    admissions.collect()
}

type Answer = Result<Result<Confirmed<()>, SandboxStoreError>, ApplyError>;

async fn published(body: Body, keys: &[&str]) -> (Answer, Vec<String>) {
    let peer = Peer::start(|_| None).await;
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let admitted = Admitted::default();
    let steps = RosterSteps {
        stage: |body: &Body, _| {
            let staged = body
                .0
                .map_err(|text| ApplyError::Driver(Error::custom(text)));
            Box::pin(std::future::ready(staged))
        },
        admit_agent: |admitted: &Admitted, admission, _| {
            let key = admission.creation_key.clone();
            let answer = match key.as_str() {
                "refused" => Err(AdmissionError::Domain(SandboxStoreError::Conflict)),
                "present" => Err(AdmissionError::AgentDuplicate),
                "driver" => Err(AdmissionError::Driver(Error::custom("roster"))),
                _ => Ok(AdmissionReceipt::Existing(Box::new(creation(1)))),
            };
            admitted.0.lock().unwrap().push(key);
            Box::pin(std::future::ready(answer))
        },
    };
    let answer = publish(&admitted, &body, steps, &pinned(keys), &mut scope).await;
    (answer, admitted.0.into_inner().unwrap())
}

#[tokio::test]
async fn only_an_applied_publication_admits_its_agents() {
    for parent in [
        Confirmed::Replayed(()),
        Confirmed::StaleFence,
        Confirmed::Superseded,
    ] {
        assert!(!admits_roster(&parent));
        let (answer, admitted) = published(Body(Ok(parent)), &["one"]).await;
        assert!(matches!(answer, Ok(Ok(result)) if result == parent));
        assert!(admitted.is_empty());
    }
    let applied = Confirmed::Applied(());
    assert!(admits_roster(&applied));
    for keys in [&[][..], &["one", "two"]] {
        let (answer, admitted) = published(Body(Ok(applied)), keys).await;
        assert!(matches!(answer, Ok(Ok(result)) if result == applied));
        assert_eq!(admitted, keys);
    }
    // A parent that is not written has no Agents.
    let (answer, admitted) = published(Body(Err("parent")), &["one"]).await;
    assert!(matches!(answer, Err(ApplyError::Driver(_))) && admitted.is_empty());
}

#[tokio::test]
async fn a_refused_agent_is_no_failure_of_the_publication() {
    use cma_core_store::agent_admission_errors::rules::AdmissionError as Refused;
    assert_eq!(roster_refusal(Refused::<u8, bool>::Domain(3), 7), Ok(3));
    assert_eq!(
        roster_refusal(Refused::<u8, bool>::AgentDuplicate, 7),
        Ok(7)
    );
    assert_eq!(roster_refusal(Refused::<u8, _>::Driver(true), 7), Err(true));
    for (key, refusal) in [
        ("refused", SandboxStoreError::Conflict),
        ("present", SandboxStoreError::Duplicate),
    ] {
        let body = Body(Ok(Confirmed::Applied(())));
        let (answer, admitted) = published(body, &["one", key, "two"]).await;
        assert!(matches!(answer, Ok(Err(error)) if error == refusal));
        assert_eq!(admitted, ["one", key]);
    }
    let body = Body(Ok(Confirmed::Applied(())));
    let (answer, admitted) = published(body, &["driver", "two"]).await;
    assert!(matches!(answer, Err(ApplyError::Driver(_))));
    assert_eq!(admitted, ["driver"]);
}
