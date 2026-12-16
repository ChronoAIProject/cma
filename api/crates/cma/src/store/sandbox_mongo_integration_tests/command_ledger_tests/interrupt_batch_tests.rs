use super::*;
use crate::store::agent_commands::{read_command_lane, worker_apply, ApplyError};
use layer2_core::sandbox::AgentOperationDelivery;

enum Fault {
    Revision,
    Seal,
    Lane,
    DuplicateAudit,
    Command(i32),
}

async fn run(fault: Fault) {
    let app = format!("stop-batch-{}", uuid::Uuid::new_v4().simple());
    let name = format!("cma_stop_batch_{}", uuid::Uuid::new_v4().simple());
    let uri = match fault {
        Fault::Command(_) => "CHRONO_TEST_MONGODB_FAILPOINT_URI",
        _ => "CHRONO_TEST_MONGODB_URI",
    };
    let mut options = ClientOptions::parse(std::env::var(uri).unwrap())
        .await
        .unwrap();
    options.app_name = Some(app.clone());
    let client = Client::with_options(options).unwrap();
    let (store, agent, request, _) = composed(&name, &client).await;
    let evidence = request.command.admission_audit.clone().unwrap();
    let queued = store
        .reserve_targeted_control(request)
        .await
        .unwrap()
        .record;
    let id = &queued.receipt.envelope.command_id;
    let lane_key = doc! {"_id":agent.id.as_str()};
    let original = store
        .agent_command_orders
        .find_one(lane_key.clone())
        .await
        .unwrap()
        .unwrap();
    let mut lane = read_command_lane(&original, agent.id.as_str()).unwrap();
    let mut bound = queued.clone();
    let now = layer2_core::now_rfc3339();
    let claim = super::super::work_tests::claim_request(&agent, "worker", &now);
    assert!(lane.claim(&mut bound, &claim).unwrap());
    let dispatch = CommandDispatch {
        claim: lane.lease.as_ref().unwrap().claim.clone(),
        operation_sequence: agent.conversation.last_seq + 1,
        turn_sequence: agent.conversation.active_turn.unwrap(),
        runtime_generation: 1,
        delivery: AgentOperationDelivery::DispatchFenced,
        fenced_at: now,
    };
    bound.revision += 1;
    bound.status = AgentResponseStatus::InProgress;
    bound.work.dispatch = Some(dispatch.clone());
    let audit = CommandAuthorizationAudit::new(
        &bound,
        CommandAuthorizationEffect::Dispatch { dispatch },
        vec![evidence],
    )
    .unwrap();
    let key = doc! {"_id":id.as_str()};
    let mut revision = queued.revision;
    let admin = client.database("admin");
    match fault {
        Fault::Revision => revision += 1,
        Fault::Seal => {
            store
                .agent_commands
                .update_one(key.clone(), doc! {"$set":{"channel_history_seal":true}})
                .await
                .unwrap();
        }
        Fault::Lane => {
            store
                .agent_command_orders
                .delete_one(lane_key.clone())
                .await
                .unwrap();
        }
        Fault::DuplicateAudit => {
            store
                .command_authorization_audits
                .insert_one(doc! {"_id":&audit.id})
                .await
                .unwrap();
        }
        Fault::Command(code) => {
            admin
                .run_command(doc! {
                    "configureFailPoint":"failCommand","mode":{"times":1_i32},
                    "data":{"failCommands":["bulkWrite"],"appName":&app,"errorCode":code},
                })
                .await
                .unwrap();
        }
    }
    let before = store
        .agent_commands
        .find_one(key.clone())
        .await
        .unwrap()
        .unwrap();
    let mut tx = client.start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    store
        .agents
        .find_one(lane_key.clone())
        .session(&mut tx)
        .await
        .unwrap()
        .unwrap();
    let result =
        worker_apply::write_interrupt(&store, &bound, revision, &lane, &audit, &mut tx).await;
    if matches!(fault, Fault::Command(_)) {
        admin
            .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
            .await
            .unwrap();
    }
    if matches!(fault, Fault::Command(59)) {
        result.unwrap();
        tx.commit_transaction().await.unwrap();
        assert_eq!(store.get_command(id).await.unwrap().as_ref(), Some(&bound));
        let row = store
            .agent_command_orders
            .find_one(lane_key)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(read_command_lane(&row, agent.id.as_str()).unwrap(), lane);
        assert_eq!(
            store
                .command_authorization_audits
                .count_documents(doc! {"command_id":id.as_str()})
                .await
                .unwrap(),
            2
        );
    } else {
        let error = result.unwrap_err();
        match fault {
            Fault::Revision | Fault::Seal | Fault::Lane => assert!(matches!(
                error,
                ApplyError::Domain(CommandLedgerError::Conflict)
            )),
            _ => assert!(matches!(error, ApplyError::Driver(_))),
        }
        tx.abort_transaction().await.unwrap();
        assert_eq!(
            store.agent_commands.find_one(key).await.unwrap().unwrap(),
            before
        );
        let after = store.agent_command_orders.find_one(lane_key).await.unwrap();
        assert_eq!(after, (!matches!(fault, Fault::Lane)).then_some(original));
        assert_eq!(
            store
                .command_authorization_audits
                .count_documents(doc! {"command_id":id.as_str()})
                .await
                .unwrap(),
            1
        );
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn interrupt_batch_aborts_partial_matches_and_failed_audits() {
    for fault in [
        Fault::Revision,
        Fault::Seal,
        Fault::Lane,
        Fault::DuplicateAudit,
    ] {
        run(fault).await;
    }
}

#[tokio::test]
#[ignore = "requires failCommand on a disposable MongoDB replica set"]
async fn interrupt_batch_only_falls_back_for_unknown_command() {
    run(Fault::Command(59)).await;
    run(Fault::Command(50)).await;
}
