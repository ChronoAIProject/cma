//! Every name that the command rules give to a value of another owner, and every field that a comparison covers.
use super::{
    fixtures::{caller_context, submission, Harness},
    *,
};
use crate::agent_command_service::{
    admission_rules::StoreEnd,
    caller_rules::Caller as CallerKind,
    record::*,
    refresh_rules::{AgentState, ParentState},
};
use layer2_core::{
    resource_access::{AccessDecision, MembershipError, ResourceAccessStoreError},
    sandbox::{
        agent_io::{AgentEventKind, AgentMessageRole},
        binding::{
            test_support::{fixture, profile, ready_conversation},
            BindingConversationAuthority,
        },
        model_credit::{
            Checkpoint, CredentialBinding, CredentialSource as PaidCredential,
            FundedCommandIdentity, PayerBinding, PhaseId, PhaseState, Reservation,
        },
        AgentOperationKind, AgentOrigin, AgentReadError, AgentStatus, FirstMessageDelivery,
        SandboxOrigin, SandboxStatus, WorkspaceOrigin,
    },
    SandboxId, SubjectId, WorkspaceId, WorktreeId,
};
use std::num::NonZeroU64;

/// Every error of the ledger with its name for the command rules.
fn ledger_errors() -> [(CommandLedgerError, StoreEnd); 15] {
    use layer2_core::budget::BudgetError;
    [
        (
            CommandLedgerError::Budget(BudgetError::Unavailable),
            StoreEnd::Refused,
        ),
        (
            CommandLedgerError::OwnerBudgetExhausted { reset_at: 1 },
            StoreEnd::Refused,
        ),
        (CommandLedgerError::AdmissionPaused, StoreEnd::Refused),
        (
            CommandLedgerError::SessionCapacityUnavailable,
            StoreEnd::Refused,
        ),
        (
            CommandLedgerError::ApprovalRequiresExternalCaller,
            StoreEnd::Refused,
        ),
        (CommandLedgerError::Invalid, StoreEnd::Refused),
        (CommandLedgerError::NotFound, StoreEnd::Refused),
        (CommandLedgerError::IdempotencyConflict, StoreEnd::Refused),
        (CommandLedgerError::StaleClaim, StoreEnd::Refused),
        (CommandLedgerError::NotAdmissible, StoreEnd::Refused),
        (CommandLedgerError::QueueFull, StoreEnd::Refused),
        (CommandLedgerError::KnownAborted, StoreEnd::KnownAborted),
        (CommandLedgerError::Conflict, StoreEnd::Conflict),
        (CommandLedgerError::Unavailable, StoreEnd::Unavailable),
        (CommandLedgerError::ControlBusy, StoreEnd::Undecided),
    ]
}

#[test]
fn every_caller_has_its_name() {
    let subject = SubjectId::new("owner");
    for (actor, expected) in [
        (
            AgentActor::Human {
                subject: subject.clone(),
            },
            CallerKind::Human,
        ),
        (
            AgentActor::Api {
                subject: subject.clone(),
                delegation_id: None,
            },
            CallerKind::Api,
        ),
        (
            AgentActor::Api {
                subject: subject.clone(),
                delegation_id: Some("delegation".into()),
            },
            CallerKind::DelegatedApi,
        ),
        (
            AgentActor::Trigger {
                subject,
                launch_id: layer2_core::LaunchId("launch".into()),
            },
            CallerKind::Other,
        ),
        (
            AgentActor::Channel {
                bridge_id: "bridge".into(),
                grant_id: "grant".into(),
                platform: "platform".into(),
                chat_id: "chat".into(),
                sender_id: "sender".into(),
            },
            CallerKind::Other,
        ),
    ] {
        assert_eq!(caller(&actor), expected, "{actor:?}");
    }
}

#[test]
fn every_store_answer_has_its_name() {
    for (error, expected) in ledger_errors() {
        assert_eq!(refusal_end(&error), expected, "{error:?}");
        assert_eq!(store_end(&Err(error)), expected);
    }
    assert_eq!(
        refusal_end(&CommandLedgerError::Corrupt),
        StoreEnd::Undecided
    );
}

#[test]
fn only_a_store_refusal_of_a_control_is_named() {
    for (error, expected) in ledger_errors() {
        assert_eq!(control_end(&error.into()), expected);
    }
    for error in [
        TargetedControlError::CapabilityUnsupported,
        TargetedControlError::NotAdmitted,
        CommandAdmissionError::ModelMismatch.into(),
        CommandAdmissionError::from(CommandAuthorizationError::Unavailable).into(),
        CommandAdmissionError::from(ResourceAccessError::Store(
            ResourceAccessStoreError::Conflict,
        ))
        .into(),
    ] {
        assert_eq!(control_end(&error), StoreEnd::Refused, "{error:?}");
    }
}

#[test]
fn only_a_conflicting_edit_is_logged() {
    for (error, _) in ledger_errors() {
        // A known abort has the public code of a conflict, but it is not logged as one.
        let logged = [
            CommandLedgerError::Conflict,
            CommandLedgerError::StaleClaim,
            CommandLedgerError::NotAdmissible,
        ]
        .contains(&error);
        assert_eq!(edit_conflict(&error), logged, "{error:?}");
    }
    assert_eq!(
        CommandLedgerError::KnownAborted.code(),
        CommandLedgerError::Conflict.code()
    );
    assert!(!edit_conflict(&CommandLedgerError::Corrupt));
}

#[test]
fn only_an_absent_record_is_not_found() {
    assert_eq!(
        unread(&AgentReadError::NotFound),
        CommandLedgerError::NotFound
    );
    for error in [
        AgentReadError::Access(ResourceAccessError::Access(AccessError::NotFound)),
        AgentReadError::Forbidden,
        AgentReadError::SandboxMissing,
        AgentReadError::InvalidPage,
        AgentReadError::TranscriptPaginationRequired,
        AgentReadError::AnswerPreparationRequired,
        AgentReadError::CapabilityUnsupported {
            capability: layer2_core::RuntimeCapability::Conversation,
        },
        AgentReadError::ResourcesUnsupported("reading".into()),
        AgentReadError::HistoryRuntimeUnavailable,
        AgentReadError::CaptureAdvanced,
        AgentReadError::CommandOutputMismatch,
        AgentReadError::Corrupt("record".into()),
        AgentReadError::Unavailable("store".into()),
    ] {
        assert_eq!(unread(&error), CommandLedgerError::Unavailable, "{error:?}");
    }
}

#[test]
fn every_agent_state_has_its_name() {
    for (status, expected) in [
        (AgentStatus::Starting, AgentState::Other),
        (AgentStatus::Ready, AgentState::Ready),
        (AgentStatus::Working, AgentState::Working),
        (AgentStatus::WaitingApproval, AgentState::WaitingApproval),
        (AgentStatus::Paused, AgentState::Other),
        (AgentStatus::Stopping, AgentState::Other),
        (AgentStatus::Stopped, AgentState::Other),
        (AgentStatus::Restarting, AgentState::Other),
        (AgentStatus::Deleting, AgentState::Other),
        (AgentStatus::Failed, AgentState::Other),
        (AgentStatus::Deleted, AgentState::Other),
    ] {
        assert_eq!(agent_state(status), expected, "{status:?}");
    }
}

#[test]
fn only_an_active_sandbox_is_named() {
    for (status, expected) in [
        (SandboxStatus::Provisioning, ParentState::Other),
        (SandboxStatus::Active, ParentState::Active),
        (SandboxStatus::Pausing, ParentState::Other),
        (SandboxStatus::Paused, ParentState::Other),
        (SandboxStatus::Reviving, ParentState::Other),
        (SandboxStatus::Rotating, ParentState::Other),
        (SandboxStatus::Retiring, ParentState::Other),
        (SandboxStatus::Failed, ParentState::Other),
        (SandboxStatus::Retired, ParentState::Other),
    ] {
        assert_eq!(parent_state(status), expected, "{status:?}");
    }
}

#[tokio::test]
async fn a_blank_boot_is_no_boot() {
    let (authorized, _) = prepared().await;
    let mut runtime = authorized.snapshot.lineage.sandbox.runtime.unwrap();
    assert!(!booted(None));
    for (boot, named) in [
        (None, false),
        (Some(""), false),
        (Some(" \t\n"), false),
        (Some("boot"), true),
        (Some(" boot "), true),
    ] {
        runtime.boot_id = boot.map(str::to_owned);
        assert_eq!(booted(Some(&runtime)), named, "{boot:?}");
    }
}

#[test]
fn only_a_queued_first_message_waits() {
    for (state, waits) in [
        (FirstMessageDelivery::Queued, true),
        (FirstMessageDelivery::DispatchFenced, false),
        (FirstMessageDelivery::WriteConfirmed, false),
        (FirstMessageDelivery::ExecutionObserved, false),
        (FirstMessageDelivery::Completed, false),
        (FirstMessageDelivery::Failed, false),
        (FirstMessageDelivery::RecoveryRequired, false),
    ] {
        assert_eq!(first_message_waits(state), waits, "{state:?}");
    }
}

#[test]
fn only_a_user_message_is_looked_up() {
    let message = |role| AgentEventKind::Message {
        role,
        content: "text".into(),
    };
    assert!(user_message(Some(&message(AgentMessageRole::User))));
    assert!(!user_message(Some(&message(AgentMessageRole::Assistant))));
    for kind in [
        AgentEventKind::ConversationAvailable,
        AgentEventKind::RuntimeChanged,
        AgentEventKind::TurnStarted { turn_sequence: 1 },
        AgentEventKind::TurnCompleted { turn_sequence: 1 },
        AgentEventKind::TurnCancelled { turn_sequence: 1 },
    ] {
        assert!(!user_message(Some(&kind)), "{kind:?}");
    }
    assert!(!user_message(None));
}

fn store_errors() -> [ResourceAccessStoreError; 9] {
    [
        ResourceAccessStoreError::Unavailable,
        ResourceAccessStoreError::ShareRecipientUnavailable,
        ResourceAccessStoreError::NotFound,
        ResourceAccessStoreError::Conflict,
        ResourceAccessStoreError::Corrupt,
        ResourceAccessStoreError::UnsafeInteractiveShare,
        ResourceAccessStoreError::Capacity,
        ResourceAccessStoreError::Invalid,
        ResourceAccessStoreError::IdempotencyConflict,
    ]
}

fn access_errors() -> [AccessError; 4] {
    [
        AccessError::NotFound,
        AccessError::Forbidden,
        AccessError::RevalidationRequired,
        AccessError::UnsafeInteractiveShare,
    ]
}

#[test]
fn only_an_interrupted_release_is_repeated() {
    assert!(!release_interrupted(&Ok(())));
    for (at, error) in store_errors().into_iter().enumerate() {
        let release = Err(ResourceAccessError::Store(error));
        assert_eq!(release_interrupted(&release), at == 0, "{release:?}");
    }
    for error in access_errors() {
        assert!(!release_interrupted(&Err(ResourceAccessError::Access(
            error
        ))));
    }
    for error in [
        ResourceAccessError::AccountDeletionInProgress,
        ResourceAccessError::OwnerAgentSandboxMissing,
        ResourceAccessError::Membership(MembershipError::Unavailable),
    ] {
        assert!(!release_interrupted(&Err(error)));
    }
}

#[test]
fn only_an_absent_or_forbidden_resource_is_expected() {
    for (at, error) in access_errors().into_iter().enumerate() {
        let error = CommandAdmissionError::from(ResourceAccessError::Access(error));
        assert_eq!(expected_absence(&error), at < 2, "{error:?}");
    }
    assert!(expected_absence(&CommandLedgerError::NotFound.into()));
    for (error, _) in ledger_errors() {
        let absent = error == CommandLedgerError::NotFound;
        assert_eq!(expected_absence(&error.into()), absent);
    }
    for error in store_errors() {
        assert!(!expected_absence(&ResourceAccessError::Store(error).into()));
    }
    for error in [
        CommandAdmissionError::ModelMismatch,
        CommandAuthorizationError::Revoked.into(),
        ResourceAccessError::Membership(MembershipError::NotMember).into(),
        ResourceAccessError::AccountDeletionInProgress.into(),
        ResourceAccessError::OwnerAgentSandboxMissing.into(),
    ] {
        assert!(!expected_absence(&error), "{error:?}");
    }
}

#[test]
fn a_receipt_view_is_the_same_only_in_every_field() {
    let view = CommandReceiptView {
        command_id: AgentCommandId("cmd_a".into()),
        agent_id: AgentId("agt_a".into()),
        response_id: Some(AgentResponseId("rsp_a".into())),
        admitted_at: "2026-09-05T00:00:00Z".into(),
        agent_order: 4,
        event_cursor: 5,
    };
    assert!(same_receipt_view(&view, &view.clone()));
    let changes: [fn(&mut CommandReceiptView); 7] = [
        |view| view.command_id = AgentCommandId("cmd_b".into()),
        |view| view.agent_id = AgentId("agt_b".into()),
        |view| view.response_id = Some(AgentResponseId("rsp_b".into())),
        |view| view.response_id = None,
        |view| view.admitted_at = "2026-09-05T00:00:01Z".into(),
        |view| view.agent_order += 1,
        |view| view.event_cursor += 1,
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let mut other = view.clone();
        change(&mut other);
        assert!(!same_receipt_view(&view, &other), "{at}");
    }
}

#[test]
fn a_checkpoint_is_the_same_only_in_every_field() {
    let number = |value| NonZeroU64::new(value).unwrap();
    let checkpoint = Checkpoint {
        reservation: Reservation {
            id: PhaseId {
                turn: "turn-a".into(),
                phase: 0,
            },
            command: Some(FundedCommandIdentity {
                command_id: AgentCommandId("cmd_a".into()),
                response_id: AgentResponseId("rsp_a".into()),
                intent_fingerprint: "a".repeat(64),
            }),
            binding: PayerBinding {
                credential: CredentialBinding {
                    source: PaidCredential::Managed,
                    generation: number(1),
                    route: "route-a".into(),
                },
                payer: "payer-a".into(),
                pool: "pool-a".into(),
            },
            limit: number(100),
            request_digest: [1; 32],
        },
        version: number(1),
        state: PhaseState::Reserved,
    };
    assert!(same_checkpoint(&checkpoint, &checkpoint.clone()));
    let changes: [fn(&mut Checkpoint); 16] = [
        |held| held.reservation.id.turn = "turn-b".into(),
        |held| held.reservation.id.phase = 1,
        |held| held.reservation.command = None,
        |held| {
            held.reservation.command.as_mut().unwrap().command_id = AgentCommandId("cmd_b".into())
        },
        |held| {
            held.reservation.command.as_mut().unwrap().response_id = AgentResponseId("rsp_b".into())
        },
        |held| {
            held.reservation
                .command
                .as_mut()
                .unwrap()
                .intent_fingerprint = "b".repeat(64)
        },
        |held| held.reservation.binding.credential.source = PaidCredential::Own,
        |held| held.reservation.binding.credential.generation = NonZeroU64::new(2).unwrap(),
        |held| held.reservation.binding.credential.route = "route-b".into(),
        |held| held.reservation.binding.payer = "payer-b".into(),
        |held| held.reservation.binding.pool = "pool-b".into(),
        |held| held.reservation.limit = NonZeroU64::new(101).unwrap(),
        |held| held.reservation.request_digest = [2; 32],
        |held| held.reservation.request_digest[31] = 0,
        |held| held.version = NonZeroU64::new(2).unwrap(),
        |held| held.state = PhaseState::InFlight,
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let mut other = checkpoint.clone();
        change(&mut other);
        assert!(!same_checkpoint(&checkpoint, &other), "{at}");
        assert!(!same_checkpoint(&other, &checkpoint), "{at}");
    }
}

#[test]
fn the_later_deadline_text_is_kept() {
    let early = "2026-09-05T00:00:00Z".to_owned();
    let late = "2026-09-05T00:00:01Z".to_owned();
    assert_eq!(later_deadline(early.clone(), late.clone()), late);
    assert_eq!(later_deadline(late.clone(), early), late);
    assert_eq!(later_deadline(late.clone(), late.clone()), late);
}

async fn prepared() -> (AuthorizedResource, CommandReservation) {
    let h = Harness::new("custody-1", None).await;
    h.service
        .prepare(
            &caller_context("owner", None),
            "selected-credential",
            CommandSubmissionSource::Api,
            submission("names"),
        )
        .await
        .unwrap()
}

async fn bound() -> BindingConversationAuthority {
    let f = fixture();
    let binding = f
        .ready_with_profile(profile("Names of a command"), None)
        .await;
    let conversation = ready_conversation(&f, &binding).await;
    BindingConversationAuthority {
        binding,
        conversation,
    }
}

#[tokio::test]
async fn a_live_scope_is_the_same_only_in_every_value() {
    let first = prepared().await;
    let fresh = prepared().await;
    let same = |fresh: &(AuthorizedResource, CommandReservation)| {
        same_live_scope((&first.0, &first.1), (&fresh.0, &fresh.1))
    };
    assert!(same(&fresh));

    let mut runtime = prepared().await;
    runtime.1.parent.runtime.as_mut().unwrap().runtime_id = "another".into();
    assert!(!same(&runtime));
    runtime.1.parent.runtime = None;
    assert!(!same(&runtime));

    let mut binding = prepared().await;
    binding.1.binding = Some(bound().await);
    assert!(!same(&binding));

    let mut shares = prepared().await;
    shares.0.decision.share_revisions.push(("share".into(), 1));
    assert!(!same(&shares));

    let mut capabilities = prepared().await;
    capabilities.0.decision = AccessDecision::guild_launch(ResourceCapability::Interact);
    assert_eq!(
        capabilities.0.decision.share_revisions,
        first.0.decision.share_revisions
    );
    assert!(!same(&capabilities));
}

type Change = (&'static str, fn(&mut AuthorizedResource));

fn sandbox(resource: &mut AuthorizedResource) -> &mut layer2_core::sandbox::Sandbox {
    &mut resource.snapshot.lineage.sandbox
}

fn workspace(resource: &mut AuthorizedResource) -> &mut layer2_core::sandbox::Workspace {
    resource.snapshot.lineage.workspace.as_mut().unwrap()
}

fn worktree(resource: &mut AuthorizedResource) -> &mut layer2_core::sandbox::Worktree {
    resource.snapshot.lineage.worktree.as_mut().unwrap()
}

fn agent(resource: &mut AuthorizedResource) -> &mut layer2_core::sandbox::Agent {
    resource.snapshot.lineage.agent.as_mut().unwrap()
}

async fn expect_names(refresh: RevisionRefresh, changes: &[Change]) {
    let (mut previous, request) = prepared().await;
    agent(&mut previous).revision = 5;
    sandbox(&mut previous).revision = 5;
    assert_eq!(
        refresh.target_mismatches(&previous, &previous, &request),
        Vec::<&str>::new()
    );
    for (name, change) in changes {
        // Each prepared Sandbox has a Home of its own, so the unchanged records are copied.
        let (mut next, _) = prepared().await;
        next.snapshot.lineage = previous.snapshot.lineage.clone();
        change(&mut next);
        assert_eq!(
            refresh.target_mismatches(&previous, &next, &request),
            [*name]
        );
    }
}

#[tokio::test]
async fn every_changed_value_of_a_creation_is_named() {
    let changes: [Change; 30] = [
        ("agent.id", |next| agent(next).id = AgentId("other".into())),
        ("agent.owner", |next| {
            agent(next).owner = SubjectId::new("other")
        }),
        ("agent.sandbox_id", |next| {
            agent(next).sandbox_id = SandboxId("other".into())
        }),
        ("agent.workspace_id", |next| {
            agent(next).workspace_id = WorkspaceId("other".into())
        }),
        ("agent.worktree_id", |next| {
            agent(next).worktree_id = WorktreeId("other".into())
        }),
        ("agent.creation_key", |next| {
            agent(next).creation_key = "other".into()
        }),
        ("agent.creation_fingerprint", |next| {
            agent(next).creation_fingerprint = "other".into()
        }),
        ("agent.created_at", |next| {
            agent(next).created_at = "other".into()
        }),
        ("agent.origin", |next| {
            agent(next).origin = AgentOrigin::Lifecycle {
                operation_id: "other".into(),
            }
        }),
        ("agent.revision_regressed", |next| agent(next).revision = 4),
        ("sandbox.id", |next| {
            sandbox(next).id = SandboxId("other".into())
        }),
        ("sandbox.owner", |next| {
            sandbox(next).owner = SubjectId::new("other")
        }),
        ("sandbox.created_at", |next| {
            sandbox(next).created_at = "other".into()
        }),
        ("sandbox.origin", |next| {
            sandbox(next).origin = SandboxOrigin::Trigger {
                launch_id: "other".into(),
            }
        }),
        ("sandbox.revision_regressed", |next| {
            sandbox(next).revision = 4
        }),
        ("workspace.id", |next| {
            workspace(next).id = WorkspaceId("other".into())
        }),
        ("workspace.owner", |next| {
            workspace(next).owner = SubjectId::new("other")
        }),
        ("workspace.sandbox_id", |next| {
            workspace(next).sandbox_id = SandboxId("other".into())
        }),
        ("workspace.origin", |next| {
            workspace(next).origin = WorkspaceOrigin::Trigger {
                launch_id: "other".into(),
            }
        }),
        ("workspace.profile", |next| {
            workspace(next).profile.revision += 1
        }),
        ("workspace.path", |next| {
            workspace(next).path = "/other".into()
        }),
        ("workspace.created_at", |next| {
            workspace(next).created_at = "other".into()
        }),
        ("worktree.id", |next| {
            worktree(next).id = WorktreeId("other".into())
        }),
        ("worktree.owner", |next| {
            worktree(next).owner = SubjectId::new("other")
        }),
        ("worktree.sandbox_id", |next| {
            worktree(next).sandbox_id = SandboxId("other".into())
        }),
        ("worktree.workspace_id", |next| {
            worktree(next).workspace_id = WorkspaceId("other".into())
        }),
        ("worktree.agent_id", |next| {
            worktree(next).agent_id = Some(AgentId("other".into()))
        }),
        ("worktree.path", |next| {
            worktree(next).path = "/other".into()
        }),
        ("agent_missing", |next| next.snapshot.lineage.agent = None),
        ("workspace_missing", |next| {
            next.snapshot.lineage.workspace = None
        }),
    ];
    expect_names(RevisionRefresh::Creation, &changes).await;
    expect_names(
        RevisionRefresh::Creation,
        &[("worktree_missing", |next| {
            next.snapshot.lineage.worktree = None
        })],
    )
    .await;
}

#[tokio::test]
async fn every_changed_value_of_a_running_agent_is_named() {
    let changes: [Change; 20] = [
        ("agent.revision_regressed", |next| agent(next).revision = 4),
        ("sandbox.revision_regressed", |next| {
            sandbox(next).revision = 4
        }),
        ("workspace", |next| workspace(next).revision += 1),
        ("worktree", |next| worktree(next).revision += 1),
        ("agent_missing", |next| next.snapshot.lineage.agent = None),
        ("agent.id", |next| agent(next).id = AgentId("other".into())),
        ("agent.owner", |next| {
            agent(next).owner = SubjectId::new("other")
        }),
        ("agent.creation_key", |next| {
            agent(next).creation_key = "other".into()
        }),
        ("agent.created_at", |next| {
            agent(next).created_at = "other".into()
        }),
        ("agent.stopped_at", |next| {
            agent(next).stopped_at = Some("other".into())
        }),
        ("agent.work.next_fence", |next| {
            agent(next).work.next_fence += 1
        }),
        ("agent.work.operation_fence", |next| {
            let fence = agent(next).operation_fence() + 1;
            agent(next).hydrate_operation_fence(fence)
        }),
        ("agent.work.warm_conversation_id", |next| {
            agent(next).work.warm_conversation_id = Some("other".into())
        }),
        ("agent.conversation.conversation_id", |next| {
            agent(next).conversation.conversation_id = Some("other".into())
        }),
        ("agent.conversation.runtime_generation", |next| {
            agent(next).conversation.runtime_generation = Some(99)
        }),
        ("sandbox.name", |next| sandbox(next).name = "other".into()),
        ("sandbox.owner", |next| {
            sandbox(next).owner = SubjectId::new("other")
        }),
        ("sandbox.runtime", |next| sandbox(next).runtime = None),
        ("sandbox.created_at", |next| {
            sandbox(next).created_at = "other".into()
        }),
        ("sandbox.retired_at", |next| {
            sandbox(next).retired_at = Some("other".into())
        }),
    ];
    expect_names(RevisionRefresh::Retained, &changes).await;
    expect_names(
        RevisionRefresh::RetainedControl(AgentOperationKind::Interrupt),
        &changes,
    )
    .await;
}
