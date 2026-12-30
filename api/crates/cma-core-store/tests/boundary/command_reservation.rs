use cma_core_store::command_reservation::{
    execute_preflight, reserve_guarded, rules::Preflight, should_notify, ReservationGuard,
};
use layer2_core::{
    ids::{AgentCommandId, AgentResponseId},
    resource_access::ResourcePolicyFence,
    sandbox::{
        agent_io::{
            AgentActor, AgentAuthorizationRevision, AgentCommand, AgentCommandEnvelope,
            AgentCommandSource, AgentOwner, AgentSourceKind, CommandLedgerError,
            CommandReservation, CommandReservationResult, AGENT_IO_SCHEMA_VERSION,
        },
        store::SandboxMutationGuard,
        SandboxStatus,
    },
    AgentId, SandboxId, SubjectId,
};
use std::{cell::RefCell, future::ready};

fn request(command: AgentCommand) -> CommandReservation {
    let owner = SubjectId::new("fixture-owner");
    let sandbox_id = SandboxId("fixture-sandbox".into());
    let response_id =
        matches!(command, AgentCommand::Message { .. }).then(AgentResponseId::generate);
    CommandReservation {
        binding: None,
        envelope: AgentCommandEnvelope {
            continuation: None,
            schema_version: AGENT_IO_SCHEMA_VERSION,
            command_id: AgentCommandId::generate(),
            agent_id: AgentId("fixture-agent".into()),
            owner: AgentOwner::Person {
                subject: owner.clone(),
            },
            actor: AgentActor::Human {
                subject: owner.clone(),
            },
            source: AgentCommandSource {
                kind: AgentSourceKind::UserInterface,
                reference: "fixture".into(),
            },
            correlation_id: "fixture".into(),
            request_fingerprint: command.fingerprint().unwrap(),
            authorization: AgentAuthorizationRevision {
                replay_principal: None,
                authority_id: "fixture-authority".into(),
                policy_revision: 1,
                grant_revision: None,
            },
            command,
        },
        key_sha256: "a".repeat(64),
        response_id,
        admitted_at: "2026-01-01T00:00:00Z".into(),
        queue_deadline: "2026-01-01T00:01:00Z".into(),
        queue_capacity: 2,
        expected_agent_revision: 1,
        parent: SandboxMutationGuard {
            sandbox_id: sandbox_id.clone(),
            owner,
            expected_revision: 1,
            status: SandboxStatus::Active,
            op_lease: None,
            runtime: None,
            background_checkpoint: None,
            checkpoint_epoch_high_water: 0,
        },
        policy: ResourcePolicyFence {
            sandbox_id,
            sandbox_created_at: "2026-01-01T00:00:00Z".into(),
            policy_revision: 0,
        },
        authority_deadline: None,
        admission_audit: None,
    }
}

#[test]
fn preflight_refuses_in_order_and_stops_at_the_first_failure() {
    use Preflight::*;
    for (refusal, expected) in [
        (Some(RequireNonChannel), &[RequireNonChannel][..]),
        (Some(Validate), &[RequireNonChannel, Validate][..]),
        (
            Some(RequireCurrentAuthority),
            &[RequireNonChannel, Validate, RequireCurrentAuthority][..],
        ),
        (
            None,
            &[RequireNonChannel, Validate, RequireCurrentAuthority][..],
        ),
    ] {
        let mut steps = Vec::new();
        let result = execute_preflight(|step| {
            steps.push(step);
            if Some(step) == refusal {
                Err(step)
            } else {
                Ok(())
            }
        });
        assert_eq!(result, refusal.map_or(Ok(()), Err));
        assert_eq!(steps, expected);
    }
}

#[tokio::test]
async fn exact_guard_reaches_the_transaction_with_message_lock_held() {
    struct PlatformGuard<'a>(&'a RefCell<Vec<&'static str>>);
    impl Drop for PlatformGuard<'_> {
        fn drop(&mut self) {
            self.0.borrow_mut().push("release platform");
        }
    }

    let recorded = RefCell::new(Vec::new());
    let message = request(AgentCommand::message("fixture"));
    let sequence = &recorded;
    let pending = &message;
    let result = reserve_guarded(
        &message,
        ReservationGuard::Exact,
        || {
            recorded.borrow_mut().push("lock platform");
            ready(Some(PlatformGuard(&recorded)))
        },
        |guard| async move {
            assert!(matches!(guard, ReservationGuard::Exact));
            sequence.borrow_mut().push("reserve");
            Ok(CommandReservationResult::Created(Box::new(
                pending.record(1, 0, None)?,
            )))
        },
    )
    .await;
    assert!(should_notify(&result));
    assert_eq!(
        *recorded.borrow(),
        ["lock platform", "reserve", "release platform"]
    );

    let control = request(AgentCommand::Interrupt);
    let result = reserve_guarded(
        &control,
        ReservationGuard::Exact,
        || -> std::future::Ready<Option<()>> { panic!("control acquired platform guard") },
        |guard| {
            assert!(matches!(guard, ReservationGuard::Exact));
            ready(Err(CommandLedgerError::Conflict))
        },
    )
    .await;
    assert!(matches!(result, Err(CommandLedgerError::Conflict)));
}

#[test]
fn only_created_results_wake_admission() {
    let record = Box::new(request(AgentCommand::Interrupt).record(1, 0, None).unwrap());
    assert!(should_notify(&Ok(CommandReservationResult::Created(
        record.clone()
    ))));
    assert!(!should_notify(&Ok(CommandReservationResult::Existing(
        record
    ))));
    assert!(!should_notify(&Err(CommandLedgerError::Conflict)));
}
