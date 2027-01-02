use cma_core_store::operation_rules::startup_readback_rules::*;

#[test]
fn ready_reconciliation_reads_only_under_the_current_fence() {
    use ReadyReadFence as Fence;
    use ReadyReconcileStep as Step;
    let row = "persisted Agent";
    for (fence, observation, step) in [
        (None, Some(Some(&row)), Step::CheckFence),
        (Some(Fence::Stale), Some(Some(&row)), Step::StaleFence),
        (Some(Fence::Superseded), Some(Some(&row)), Step::Superseded),
        (Some(Fence::Current), None, Step::ReadRow),
        (Some(Fence::Current), Some(None), Step::Unresolved),
        (
            Some(Fence::Current),
            Some(Some(&row)),
            Step::ReadReceipt(&row),
        ),
    ] {
        assert_eq!(startup_ready_reconcile_step(fence, observation), step);
    }
}

#[test]
fn ready_readback_requires_every_effect_in_order() {
    use ReadyReadbackStep as Step;
    let command = "first";
    let mut facts = ReadyReadback {
        receipt: None,
        parents: None,
        publication: None,
        worktree: None,
        first_command: None,
        expected_command: Some(&command),
        release: None,
        event: None,
        log_authority: None,
        segmented_log: None,
        legacy_first: None,
        legacy_second: None,
    };
    assert_eq!(startup_ready_readback_step(&facts), Step::ReadReceipt);
    facts.receipt = Some(ReadyReceiptRead::Absent);
    assert_eq!(startup_ready_readback_step(&facts), Step::Unresolved);
    facts.receipt = Some(ReadyReceiptRead::ForeignClaim);
    assert_eq!(startup_ready_readback_step(&facts), Step::Superseded);
    facts.receipt = Some(ReadyReceiptRead::ExactClaim);
    assert_eq!(startup_ready_readback_step(&facts), Step::ReadParents);
    facts.parents = Some(false);
    assert_eq!(startup_ready_readback_step(&facts), Step::Unresolved);
    facts.parents = Some(true);
    assert_eq!(startup_ready_readback_step(&facts), Step::ReadPublication);
    facts.publication = Some(false);
    assert_eq!(startup_ready_readback_step(&facts), Step::Unresolved);
    facts.publication = Some(true);
    assert_eq!(startup_ready_readback_step(&facts), Step::ReadWorktree);
    facts.worktree = Some(false);
    assert_eq!(startup_ready_readback_step(&facts), Step::Unresolved);
    facts.worktree = Some(true);
    assert_eq!(startup_ready_readback_step(&facts), Step::ReadFirstCommand);
    facts.first_command = Some(false);
    assert_eq!(startup_ready_readback_step(&facts), Step::Unresolved);
    facts.first_command = Some(true);
    assert_eq!(
        startup_ready_readback_step(&facts),
        Step::CheckRelease(&command)
    );
    facts.release = Some(false);
    assert_eq!(startup_ready_readback_step(&facts), Step::Unresolved);
    facts.release = Some(true);
    assert_eq!(startup_ready_readback_step(&facts), Step::ReadEvent);
    facts.event = Some(false);
    assert_eq!(startup_ready_readback_step(&facts), Step::Unresolved);
    facts.event = Some(true);
    assert_eq!(startup_ready_readback_step(&facts), Step::PrepareLogRead);
    facts.log_authority = Some(false);
    assert_eq!(startup_ready_readback_step(&facts), Step::Unresolved);
    facts.log_authority = Some(true);
    assert_eq!(startup_ready_readback_step(&facts), Step::ReadSegmentedLog);
    facts.segmented_log = Some(ReadyLogRead::Different);
    assert_eq!(startup_ready_readback_step(&facts), Step::Unresolved);
    facts.segmented_log = Some(ReadyLogRead::Exact);
    assert_eq!(startup_ready_readback_step(&facts), Step::Replayed);
    facts.segmented_log = Some(ReadyLogRead::Legacy);
    assert_eq!(startup_ready_readback_step(&facts), Step::ReadLegacyFirst);
    facts.legacy_first = Some(false);
    assert_eq!(startup_ready_readback_step(&facts), Step::Unresolved);
    facts.legacy_first = Some(true);
    assert_eq!(startup_ready_readback_step(&facts), Step::ReadLegacySecond);
    facts.legacy_second = Some(false);
    assert_eq!(startup_ready_readback_step(&facts), Step::Unresolved);
    facts.legacy_second = Some(true);
    assert_eq!(startup_ready_readback_step(&facts), Step::Replayed);
    facts.expected_command = None;
    facts.release = Some(false);
    assert_eq!(startup_ready_readback_step(&facts), Step::Replayed);
    facts.receipt = Some(ReadyReceiptRead::Absent);
    assert_eq!(startup_ready_readback_step(&facts), Step::Unresolved);
    facts.receipt = Some(ReadyReceiptRead::ExactClaim);
    facts.publication = Some(false);
    assert_eq!(startup_ready_readback_step(&facts), Step::Unresolved);
}

#[test]
fn ready_log_head_accepts_only_exact_numbered_or_legacy_pairs() {
    use ReadyLogHead::{Invalid, Missing, Recorded};
    for (claim, recorded, source, head) in [
        (7, Missing, Missing, Some(7)),
        (7, Recorded(7), Recorded(7), Some(7)),
        (7, Recorded(7), Recorded(9), Some(9)),
        (7, Recorded(7), Recorded(6), None),
        (7, Recorded(6), Recorded(9), None),
        (7, Missing, Recorded(9), None),
        (7, Recorded(7), Missing, None),
        (7, Invalid, Missing, None),
        (7, Recorded(7), Invalid, None),
        (u64::MAX, Recorded(-1), Recorded(9), None),
        (u64::MAX, Missing, Missing, Some(u64::MAX)),
    ] {
        assert_eq!(startup_ready_log_head(claim, recorded, source), head);
    }
}

#[test]
fn ready_receipt_identity_checks_the_original_lineage_before_payloads() {
    use cma_sandbox_domain::status::AgentStatus;
    use ReadyReceiptIdentityStep as Step;
    let agent = ReadyAgentIdentity {
        created_at: "created",
        creation_fingerprint: "fingerprint",
        owner: "owner",
        sandbox: "sandbox",
        workspace: "workspace",
        worktree: "worktree",
    };
    let claim = ReadyReceiptIdentity {
        operation: "operation",
        origin: Some(5),
        member: "member",
        agent,
        request_digest: "digest",
        conversation: "conversation",
        generation: 16,
    };
    let stored = ReadyReceiptFields {
        operation: Some("operation"),
        origin: Some(5),
        member: Some("member"),
        created_at: Some("created"),
        agent,
        request_digest: Some("digest"),
        status: AgentStatus::WaitingApproval,
        conversation: Some("conversation"),
        generation: Some(16),
        worktree_source: Some(true),
        receiver_epoch: Some(true),
        proof_matches: true,
        first_command_matches: true,
        first_command_hold_matches: true,
    };
    for (fields, step) in [
        (stored, Step::ExactClaim),
        (
            ReadyReceiptFields {
                operation: None,
                worktree_source: None,
                ..stored
            },
            Step::ForeignClaim,
        ),
        (
            ReadyReceiptFields {
                worktree_source: None,
                ..stored
            },
            Step::CompareWorktreeSource,
        ),
        (
            ReadyReceiptFields {
                member: Some("other"),
                receiver_epoch: None,
                ..stored
            },
            Step::ForeignClaim,
        ),
        (
            ReadyReceiptFields {
                receiver_epoch: None,
                ..stored
            },
            Step::CompareReceiverEpoch,
        ),
        (
            ReadyReceiptFields {
                receiver_epoch: Some(false),
                ..stored
            },
            Step::ForeignClaim,
        ),
        (
            ReadyReceiptFields {
                origin: Some(6),
                ..stored
            },
            Step::ForeignClaim,
        ),
        (
            ReadyReceiptFields {
                request_digest: Some("other"),
                ..stored
            },
            Step::ForeignClaim,
        ),
        (
            ReadyReceiptFields {
                status: AgentStatus::Starting,
                ..stored
            },
            Step::ForeignClaim,
        ),
        (
            ReadyReceiptFields {
                conversation: Some("other"),
                ..stored
            },
            Step::ForeignClaim,
        ),
        (
            ReadyReceiptFields {
                generation: Some(15),
                ..stored
            },
            Step::ForeignClaim,
        ),
        (
            ReadyReceiptFields {
                first_command_hold_matches: false,
                ..stored
            },
            Step::ForeignClaim,
        ),
        (
            ReadyReceiptFields {
                agent: ReadyAgentIdentity {
                    worktree: "other",
                    ..agent
                },
                ..stored
            },
            Step::ForeignClaim,
        ),
    ] {
        assert_eq!(startup_ready_receipt_identity_step(&claim, &fields), step);
    }
}

#[test]
fn ready_publication_comparisons_keep_the_original_error_order() {
    use ReadyPublicationRead as Step;
    let mut evidence = ReadyPublicationFields {
        provenance: None,
        attachment: None,
        pending_provenance: false,
        pending_payload: true,
        pending_skills: false,
        has_recorded_skills: true,
        resolved_skills: None,
    };
    assert_eq!(
        startup_ready_publication_read(&evidence),
        Step::CompareProvenance
    );
    evidence.provenance = Some(false);
    assert_eq!(startup_ready_publication_read(&evidence), Step::Unresolved);
    evidence.provenance = Some(true);
    assert_eq!(
        startup_ready_publication_read(&evidence),
        Step::CompareAttachment
    );
    evidence.attachment = Some(false);
    assert_eq!(startup_ready_publication_read(&evidence), Step::Unresolved);
    evidence.attachment = Some(true);
    assert_eq!(startup_ready_publication_read(&evidence), Step::Unresolved);
    evidence.pending_payload = false;
    evidence.pending_skills = true;
    assert_eq!(startup_ready_publication_read(&evidence), Step::Unresolved);
    evidence.pending_skills = false;
    assert_eq!(
        startup_ready_publication_read(&evidence),
        Step::CompareSkills
    );
    evidence.resolved_skills = Some(false);
    assert_eq!(startup_ready_publication_read(&evidence), Step::Unresolved);
    evidence.has_recorded_skills = false;
    assert_eq!(startup_ready_publication_read(&evidence), Step::Exact);
}

#[test]
fn ready_worktree_exact_coordinates_precede_encoding() {
    use cma_sandbox_domain::status::WorktreeStatus;
    use ReadyWorktreeRead as Step;
    let expected = ReadyWorktreePath {
        path: "path",
        branch: "branch",
        base_commit: "base",
    };
    for (parents, status, actual, comparison, step) in [
        (
            true,
            WorktreeStatus::Ready,
            expected,
            None,
            Step::EncodeWorktree,
        ),
        (
            true,
            WorktreeStatus::Ready,
            expected,
            Some(true),
            Step::Exact,
        ),
        (
            true,
            WorktreeStatus::Ready,
            expected,
            Some(false),
            Step::Unresolved,
        ),
        (
            false,
            WorktreeStatus::Ready,
            expected,
            None,
            Step::Unresolved,
        ),
        (
            true,
            WorktreeStatus::Creating,
            expected,
            None,
            Step::Unresolved,
        ),
        (
            true,
            WorktreeStatus::Ready,
            ReadyWorktreePath {
                path: "other",
                ..expected
            },
            None,
            Step::Unresolved,
        ),
        (
            true,
            WorktreeStatus::Ready,
            ReadyWorktreePath {
                branch: "other",
                ..expected
            },
            None,
            Step::Unresolved,
        ),
        (
            true,
            WorktreeStatus::Ready,
            ReadyWorktreePath {
                base_commit: "other",
                ..expected
            },
            None,
            Step::Unresolved,
        ),
    ] {
        assert_eq!(
            startup_ready_worktree_read(parents, status, actual, expected, comparison),
            step
        );
    }
}

#[test]
fn ready_event_binds_exact_agent_and_transition_before_read() {
    use cma_sandbox_domain::status::AgentStatus;
    use ReadyEventRead as Step;
    let change = ReadyEventKind {
        agent: "agent",
        from: AgentStatus::Starting,
        to: AgentStatus::Ready,
    };
    let event = ReadyEvent {
        sandbox: "sandbox",
        sequence: 38,
        change: Some(change),
    };
    for (sandbox, agent, observed, compared, step) in [
        ("sandbox", "agent", None, None, Step::Unresolved),
        ("sandbox", "agent", Some(event), None, Step::ReadStored(38)),
        ("sandbox", "agent", Some(event), Some(true), Step::Exact),
        (
            "sandbox",
            "agent",
            Some(event),
            Some(false),
            Step::Unresolved,
        ),
        ("foreign", "agent", Some(event), None, Step::Unresolved),
        ("sandbox", "foreign", Some(event), None, Step::Unresolved),
        (
            "sandbox",
            "agent",
            Some(ReadyEvent {
                change: None,
                ..event
            }),
            None,
            Step::Unresolved,
        ),
        (
            "sandbox",
            "agent",
            Some(ReadyEvent {
                change: Some(ReadyEventKind {
                    from: AgentStatus::Working,
                    ..change
                }),
                ..event
            }),
            None,
            Step::Unresolved,
        ),
    ] {
        assert_eq!(
            startup_ready_event_read(sandbox, agent, observed, compared),
            step
        );
    }
}
