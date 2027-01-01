use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore as _;
use crate::agent_command_worker::AgentCommandWorker;
use super::*;
use layer2_core::sandbox::agent_operation_test_support::{retained_launch_home, sandbox as lifecycle_sandbox};
use layer2_core::sandbox::store::{
    SandboxInactivityPauseRequest, SandboxMaintenanceOutcome, SandboxMaintenanceStore,
};

#[tokio::test]
async fn full_followup_queue_leaves_no_extra_funding_hold() {
    let (store, access, authority, mut agent) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
    let revision = agent.revision;
    agent.status = AgentStatus::Working;
    agent.conversation.active_turn = Some(1);
    agent.revision += 1;
    store.save_agent(revision, agent).await.unwrap();

    let (funding, ledger, payer) = funded_admission_fixture();
    ledger.lock().unwrap().add(&payer, 64 * 5);
    let commands = AgentCommandService::new(store.clone(), Arc::new(access), authority)
        .with_model_credit_required(true)
        .with_model_funding(Some(funding.clone()));
    let owner = context("owner");
    let submit = |position| {
        commands.admit(
            &owner,
            "selected-credential",
            CommandSubmissionSource::Api,
            submission(&format!("followup-{position}")),
        )
    };
    for position in 1..=64 {
        let accepted = submit(position).await.unwrap();
        assert_eq!(accepted.status, AgentResponseStatus::Queued);
        assert_eq!(accepted.receipt.agent_order, position);
    }
    assert_eq!(*ledger.lock().unwrap().available(&payer), 5);
    assert!(matches!(
        submit(65).await,
        Err(CommandAdmissionError::Ledger(CommandLedgerError::QueueFull))
    ));
    assert_eq!(*ledger.lock().unwrap().available(&payer), 5);
    let page = PageRequest::default();
    let waiting = store.command_work_page(&page).await.unwrap().items;
    let holds = funding.pending_commands_for_test(&page).await.unwrap().items;
    assert_eq!(waiting.len(), 64);
    assert_eq!(
        holds,
        waiting
            .into_iter()
            .map(|command| command.receipt.envelope.command_id)
            .collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn unused_followup_budget_is_returned_once() {
    for refusal in [
        None,
        Some(CommandFailureCode::AuthorityRevoked),
        Some(CommandFailureCode::QueueTimeout),
    ] {
        let (store, access, _, mut agent) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
        let revision = agent.revision;
        agent.status = AgentStatus::Working;
        agent.conversation.active_turn = Some(1);
        agent.revision += 1;
        store.save_agent(revision, agent.clone()).await.unwrap();
        let grant = if refusal == Some(CommandFailureCode::AuthorityRevoked) {
            Some(grant(&store, ShareMode::OrgRoles).await)
        } else {
            None
        };
        let caller = context(if grant.is_some() { "admin" } else { "owner" });
        let authority = Arc::new(Authority {
            submitter: caller.caller.subject.clone(),
            ..Authority::new()
        });
        let access = Arc::new(access);
        let (funding, ledger, payer) = funded_admission_fixture();
        let commands = AgentCommandService::new(store.clone(), access.clone(), authority)
            .with_model_credit_required(true)
            .with_model_funding(Some(funding.clone()));
        let accepted = commands
            .admit(
                &caller,
                "selected-credential",
                CommandSubmissionSource::Api,
                submission("funded-followup"),
            )
            .await
            .unwrap();
        let id = &accepted.receipt.command_id;
        let command = store.get_command(id).await.unwrap().unwrap();
        assert_eq!(*ledger.lock().unwrap().available(&payer), 0);
        let mut pause = None;
        match refusal {
            Some(code) => {
                let now = if let Some(grant) = grant {
                    share(&store, Some(grant)).await;
                    assert!(access
                        .authorize_command_execution(
                            &caller,
                            "selected-credential",
                            &command.receipt.envelope,
                        )
                        .await
                        .is_err());
                    layer2_core::now_rfc3339()
                } else {
                    let start = layer2_core::seconds_from_rfc3339(&command.receipt.admitted_at).unwrap();
                    let at = |elapsed| {
                        layer2_core::rfc3339_at(
                            SystemTime::UNIX_EPOCH + Duration::from_secs(start + elapsed),
                        )
                    };
                    assert_eq!(command.queue_deadline, at(1800));
                    assert_eq!(
                        store
                            .reject_unclaimed_command(id, command.revision, code, at(1799))
                            .await,
                        Err(CommandLedgerError::Invalid)
                    );
                    assert_eq!(*ledger.lock().unwrap().available(&payer), 0);
                    let request = end_turn_before_pause(&store, &mut agent, at(1800)).await;
                    assert_eq!(
                        store
                            .preview_inactivity_pause(request.clone())
                            .await
                            .unwrap(),
                        SandboxMaintenanceOutcome::NotEligible
                    );
                    pause = Some(request);
                    at(1800)
                };
                store
                    .reject_unclaimed_command(id, command.revision, code, now)
                    .await
                    .unwrap();
            }
            None => {
                let cancelled = commands
                    .cancel_queued_response(
                        &caller,
                        "selected-credential",
                        CommandSubmissionSource::Api,
                        QueuedCancellationSubmission {
                            agent_id: agent.id,
                            target: QueuedCancellationTarget {
                                response_id: accepted.receipt.response_id.unwrap(),
                                source_command_id: id.clone(),
                                expected_command_revision: command.revision,
                            },
                            idempotency_key: "cancel-funded-followup".into(),
                        },
                    )
                    .await
                    .unwrap();
                assert_eq!(cancelled.response.status, AgentResponseStatus::Cancelled);
            }
        }
        let worker =
            AgentCommandWorker::new(store.clone(), Arc::new(NoRedispatch), "successor".into())
                .unwrap()
                .with_model_funding(Some(funding.clone()));
        for _ in 0..2 {
            assert!(worker.run_scheduled(id).await.unwrap().is_zero());
            assert_eq!(*ledger.lock().unwrap().available(&payer), 5);
            assert!(funding
                .pending_commands_for_test(&PageRequest::default())
                .await
                .unwrap()
                .items
                .is_empty());
        }
        let settled = store.get_command(id).await.unwrap().unwrap();
        assert_eq!(settled.queue_deadline, command.queue_deadline);
        if let Some(pause) = pause {
            assert_eq!(
                store.schedule_inactivity_pause(pause).await.unwrap(),
                SandboxMaintenanceOutcome::Scheduled
            );
        }
    }
}

async fn end_turn_before_pause(
    store: &InMemorySandboxStore,
    agent: &mut Agent,
    requested_at: String,
) -> SandboxInactivityPauseRequest {
    let mut sandbox = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let revision = sandbox.revision;
    let mut runtime = lifecycle_sandbox().runtime.unwrap();
    runtime.provision_generation = agent.conversation.runtime_generation;
    sandbox.lifecycle.runtime_generation_high_water = runtime.provision_generation.unwrap();
    sandbox.lifecycle.home = Some(Box::new(retained_launch_home(&sandbox.id)));
    sandbox.runtime = Some(runtime);
    sandbox.revision += 1;
    store.save_sandbox(revision, sandbox).await.unwrap();

    let revision = agent.revision;
    agent.status = AgentStatus::Ready;
    agent.conversation.active_turn = None;
    agent.revision += 1;
    store.save_agent(revision, agent.clone()).await.unwrap();
    SandboxInactivityPauseRequest {
        sandbox_id: agent.sandbox_id.clone(),
        requested_at,
        pause_after_seconds: 900,
        auto_pause_enabled: true,
        expected_policy_revision: None,
        cause: Default::default(),
    }
}
