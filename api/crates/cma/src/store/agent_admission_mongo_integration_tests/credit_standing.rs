use super::*;
use crate::store::sandbox_mongo::runtime_credit_fixture::FreshRuntimeStanding;
use cma_core_store::credit_standing::{CreditAdmission, CreditStart};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_restricted_owner_gets_no_new_agent() {
    let (client, database, store, parent, workspace, admission) = fixture("admit_credit").await;
    let standing = Arc::new(FreshRuntimeStanding::for_start(
        CreditStart::Ordinary,
        CreditAdmission::Restricted,
    ));
    store.install_credit_standing(standing.clone()).unwrap();
    // The payer is the owner of the Sandbox: one question before the admission and one in it.
    let asked = ["preflight", "session"].map(|phase| (phase, parent.owner.clone()));

    assert!(matches!(
        store.admit_agent(admission.clone()).await,
        Err(SandboxStoreError::CreditRestricted)
    ));
    assert_eq!(standing.calls(), asked);
    for rows in [&store.agents, &store.worktrees] {
        assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 0);
    }
    assert_eq!(
        store.get_workspace(&workspace.id).await.unwrap(),
        Some(workspace)
    );

    standing.set(CreditAdmission::Allowed);
    let created = store.admit_agent(admission.clone()).await.unwrap();
    assert!(matches!(created, AgentAdmissionResult::Created(_)));
    assert_eq!(standing.calls(), [asked.clone(), asked.clone()].concat());

    // The repeated request is answered by its receipt, whatever the owner may pay now.
    standing.set(CreditAdmission::Restricted);
    let repeated = store.admit_agent(admission).await.unwrap();
    assert!(matches!(repeated, AgentAdmissionResult::Existing(_)));
    let sessions = standing.calls().into_iter();
    assert_eq!(sessions.filter(|(phase, _)| *phase == "session").count(), 2);
    client.database(&database).drop().await.unwrap();
}
