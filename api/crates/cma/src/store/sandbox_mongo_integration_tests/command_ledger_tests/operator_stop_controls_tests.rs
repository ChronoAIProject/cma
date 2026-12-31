//! Controls on admitted work remain available during an operator stop.
use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::*;
use layer2_core::admission::AdmissionControlStore;
use layer2_core::sandbox::{
    AgentApprovalDecision, AgentMessageAssembly, AgentUpdateRecorder, DurableAgentUpdateRecorder,
};
use layer3_adapter::{
    ConversationUpdate, PermissionLocator, PermissionRequest, RequestPermissionRequest,
    ToolCallUpdate, ToolCallUpdateFields,
};

pub(super) async fn prepare_approval(
    store: &MongoSandboxStore,
    agent: &Agent,
    request: &mut TargetedControlReservation,
) {
    DurableAgentUpdateRecorder::new(Arc::new(store.clone()))
        .record_update(
            &agent.id,
            1,
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::Asked(PermissionRequest {
                id: "pending-approval".into(),
                locator: Some(PermissionLocator::new("private-control-locator")),
                request: RequestPermissionRequest::new(
                    "conversation",
                    ToolCallUpdate::new("call", ToolCallUpdateFields::new().title("Read file")),
                    vec![],
                ),
            }),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    let waiting = store.get_agent(&agent.id).await.unwrap().unwrap();
    request.observed_agent_revision = waiting.revision;
    request.command.expected_agent_revision = waiting.revision;
    request.command.envelope.command = AgentCommand::AnswerApproval {
        approval_id: "pending-approval".into(),
        decision: AgentApprovalDecision::Allow,
    };
    request.command.envelope.request_fingerprint =
        request.command.envelope.command.fingerprint().unwrap();
    let audit = request.command.admission_audit.as_mut().unwrap();
    audit.capability = layer2_core::resource_access::ResourceCapability::ResolveApproval;
    audit.observations[0].capabilities = vec![audit.capability];
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn operator_stop_preserves_interrupt_and_approval_admission_and_exact_replay() {
    for approval in [false, true] {
        let (client, name) = database("operator_controls").await;
        let (store, agent, mut request, _) = composed(&name, &client).await;
        crate::store::admission_control::MongoAdmissionControlStore::open(&client, &name)
            .await
            .unwrap()
            .change(
                0,
                &SubjectId::new("operator"),
                "contain new work",
                true,
                100,
            )
            .await
            .unwrap();
        if approval {
            prepare_approval(&store, &agent, &mut request).await;
        }
        let accepted = store
            .reserve_targeted_control(request.clone())
            .await
            .unwrap();
        assert_eq!(
            store.reserve_targeted_control(request).await.unwrap(),
            accepted
        );
        assert_eq!(
            store
                .agent_commands
                .count_documents(doc! {"explicit_control": {"$exists": true}})
                .await
                .unwrap(),
            1
        );
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn credit_stop_preserves_interrupts_and_receipts_but_refuses_new_approval_answers() {
    use crate::store::sandbox_mongo::runtime_credit_fixture::FreshRuntimeStanding;
    use cma_core_store::credit_standing::{CreditAdmission, CreditStart};

    let (client, interrupt_db) = database("credit_interrupt").await;
    let (store, agent, interrupt, _) = composed(&interrupt_db, &client).await;
    let standing = Arc::new(FreshRuntimeStanding::for_start(
        CreditStart::Ordinary,
        CreditAdmission::Restricted,
    ));
    store.install_credit_standing(standing.clone()).unwrap();
    let accepted = store
        .reserve_targeted_control(interrupt.clone())
        .await
        .unwrap();
    assert_eq!(
        accepted.record.receipt.envelope.command,
        AgentCommand::Interrupt
    );
    assert_eq!(
        accepted.binding.turn_sequence,
        interrupt.target.turn_sequence
    );
    assert_eq!(
        store.reserve_targeted_control(interrupt).await.unwrap(),
        accepted
    );
    assert!(standing.calls().is_empty());
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
    client.database(&interrupt_db).drop().await.unwrap();

    let (client, approval_db) = database("credit_approval").await;
    let (store, agent, mut answer, _) = composed(&approval_db, &client).await;
    prepare_approval(&store, &agent, &mut answer).await;
    let standing = Arc::new(FreshRuntimeStanding::for_start(
        CreditStart::Ordinary,
        CreditAdmission::Restricted,
    ));
    store.install_credit_standing(standing.clone()).unwrap();
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let before = snapshot(&store).await;

    assert_eq!(
        store
            .reserve_targeted_control(answer.clone())
            .await
            .unwrap_err(),
        CommandLedgerError::CreditRestricted
    );
    assert_eq!(snapshot(&store).await, before);
    assert_eq!(
        standing.calls(),
        vec![
            ("preflight", parent.owner.clone()),
            ("session", parent.owner.clone())
        ]
    );

    standing.set(CreditAdmission::Allowed);
    let accepted = store
        .reserve_targeted_control(answer.clone())
        .await
        .unwrap();
    assert_eq!(
        accepted.record.receipt.envelope.command,
        answer.command.envelope.command
    );
    let receipt_filter = doc! {"_id": accepted.binding.command_id.as_str()};
    let receipt_row = store
        .agent_commands
        .find_one(receipt_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let count = store.agent_commands.count_documents(doc! {}).await.unwrap();

    standing.set(CreditAdmission::Restricted);
    assert_eq!(
        store.reserve_targeted_control(answer).await.unwrap(),
        accepted
    );
    assert_eq!(
        store.agent_commands.find_one(receipt_filter).await.unwrap(),
        Some(receipt_row)
    );
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        count
    );
    assert_eq!(
        standing.calls(),
        vec![
            ("preflight", parent.owner.clone()),
            ("session", parent.owner.clone()),
            ("preflight", parent.owner.clone()),
            ("session", parent.owner)
        ]
    );
    client.database(&approval_db).drop().await.unwrap();
}
