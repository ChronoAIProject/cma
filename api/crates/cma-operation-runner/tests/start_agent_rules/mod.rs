use cma_operation_runner::{
    fenced_timeout::{start_agent_rules::*, Outcome, PhaseBError as TimedError, QuiescenceTarget},
    ownership::OwnerIdentity,
    receiver::{ReceiverClaim, ReceiverQuiescence, ReceiverResource},
};
use cma_runtime_wire::{
    wire::v4::{OpenAgentCompleteReceipt, OpenAgentCompleteResponse, PreparedAgentResources},
    AgentSlot, ConversationId,
};
use cma_sandbox_domain::{
    agent_startup_ready::AgentStartupReady,
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    placement::WorkScope,
    status::{AgentStatus, WorkspaceStatus},
};
use cma_types::AgentId;

#[test]
fn startup_generation_advances_or_refuses_overflow() {
    assert_eq!(startup_conversation_generation(None), Some(1));
    assert_eq!(startup_conversation_generation(Some(0)), Some(1));
    assert_eq!(startup_conversation_generation(Some(7)), Some(8));
    assert_eq!(
        startup_conversation_generation(Some(u64::MAX - 1)),
        Some(u64::MAX)
    );
    assert_eq!(startup_conversation_generation(Some(u64::MAX)), None);
}

#[test]
fn open_conversation_ids_preserve_the_wire_text_limits() {
    assert!(valid_open_conversation_id("a"));
    assert!(valid_open_conversation_id("a\u{a0}b"));
    assert!(valid_open_conversation_id(&"é".repeat(256)));
    assert!(!valid_open_conversation_id(&format!(
        "{}x",
        "é".repeat(256)
    )));
    for malformed in [
        "",
        "\u{2003}a",
        "a\u{a0}",
        "a\u{1f}b",
        "a\u{7f}b",
        "a\u{80}b",
    ] {
        assert!(!valid_open_conversation_id(malformed), "{malformed:?}");
    }
}

#[test]
fn startup_provenance_keeps_original_parent_and_runtime() {
    let admitted = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::StartAgent,
        "first".into(),
        100,
    )
    .unwrap();
    let lease = admitted.take_over("successor".into(), 200).unwrap();
    let claim = ReceiverClaim {
        sandbox: "sandbox",
        resource: ReceiverResource::Agent("agent"),
        target: ReceiverQuiescence::AgentSlot {
            runtime: "runtime",
            boot: "boot",
            slot: "agent",
            fence: 2,
        },
        lease: &lease,
        epoch: 7,
        generation: 8,
        attempt: 1,
    };
    let origin = StartupProvenance {
        sandbox: "sandbox",
        generation: 8,
        boot: "boot",
        home: "home",
        workspace: Some("workspace"),
        origin: 1,
    };
    assert!(startup_provenance_matches(
        claim,
        "workspace",
        "home",
        origin,
        1
    ));
    assert!(startup_provenance_matches(
        claim,
        "workspace",
        "home",
        origin,
        2
    ));
    assert!(!startup_provenance_matches(
        claim,
        "workspace",
        "home",
        origin,
        0
    ));
    for changed in [
        StartupProvenance {
            sandbox: "other",
            ..origin
        },
        StartupProvenance {
            generation: 7,
            ..origin
        },
        StartupProvenance {
            boot: "other",
            ..origin
        },
        StartupProvenance {
            home: "other",
            ..origin
        },
        StartupProvenance {
            workspace: Some("other"),
            ..origin
        },
        StartupProvenance {
            workspace: None,
            ..origin
        },
        StartupProvenance {
            origin: 0,
            ..origin
        },
        StartupProvenance {
            origin: 2,
            ..origin
        },
    ] {
        assert!(!startup_provenance_matches(
            claim,
            "workspace",
            "home",
            changed,
            2
        ));
    }
    let missing_home = StartupProvenance { home: "", ..origin };
    assert!(!startup_provenance_matches(
        claim,
        "workspace",
        "",
        missing_home,
        2
    ));
    let other_target = ReceiverClaim {
        target: ReceiverQuiescence::Allocation {
            id: "runtime",
            claim: None,
            controller: None,
        },
        ..claim
    };
    assert!(!startup_provenance_matches(
        other_target,
        "workspace",
        "home",
        origin,
        2
    ));
}

#[test]
fn startup_purge_requires_a_strictly_newer_fence() {
    assert!(!startup_purge_fence_is_newer(8, 7));
    assert!(!startup_purge_fence_is_newer(8, 8));
    assert!(startup_purge_fence_is_newer(8, 9));
    assert!(startup_purge_fence_is_newer(u64::MAX - 1, u64::MAX));
    assert!(!startup_purge_fence_is_newer(u64::MAX, u64::MAX));
}

#[test]
fn startup_receiver_needs_the_ready_agent_and_recorded_epoch() {
    let owner = OwnerIdentity {
        agent_id: "agent",
        instance_id: "member",
        epoch: 7,
        protocol: 1,
    };
    assert!(startup_receiver_owner_matches(owner, "agent", Some(7)));
    assert!(!startup_receiver_owner_matches(owner, "agent", None));
    assert!(!startup_receiver_owner_matches(owner, "agent", Some(6)));
    assert!(!startup_receiver_owner_matches(owner, "agent", Some(8)));
    assert!(!startup_receiver_owner_matches(owner, "other", Some(7)));
    assert!(startup_receiver_owner_matches(
        OwnerIdentity { epoch: 0, ..owner },
        "agent",
        Some(0),
    ));
}

#[test]
fn startup_reconnect_requires_the_verified_open_conversation() {
    let expected = "conversation-é";
    assert!(startup_reconnect_conversation_matches(
        expected,
        Some(expected),
    ));
    for received in [None, Some(""), Some("conversation-e\u{301}"), Some("other")] {
        assert!(!startup_reconnect_conversation_matches(expected, received));
    }
}

#[test]
fn startup_open_request_requires_every_pinned_coordinate() {
    let original = || StartupOpenIdentity {
        key: "open",
        agent_slot: "agent",
        workspace: "workspace",
        worktree: "tree",
        base_commit: "base",
    };
    assert!(startup_open_request_matches(original(), original()));
    for foreign in [
        StartupOpenIdentity {
            key: "other-open",
            ..original()
        },
        StartupOpenIdentity {
            agent_slot: "other-agent",
            ..original()
        },
        StartupOpenIdentity {
            workspace: "other-workspace",
            ..original()
        },
        StartupOpenIdentity {
            worktree: "other-tree",
            ..original()
        },
        StartupOpenIdentity {
            base_commit: "other-base",
            ..original()
        },
    ] {
        assert!(!startup_open_request_matches(original(), foreign));
    }
}

#[test]
fn startup_open_reply_requires_the_bound_slot_and_all_resources() {
    let expected = StartupOpenResources {
        agent_slot: "agent",
        worktree_path: "tree",
        branch: "branch",
        base_commit: "base",
        home: "home",
    };
    let accepts =
        |slot: &str, key: &str, resources: &StartupOpenResources<'_>, conversation: &str| {
            startup_open_reply_matches("open", slot, &expected, key, resources, conversation)
        };
    assert!(accepts("agent", "open", &expected, "conversation"));
    assert!(!accepts("other", "open", &expected, "conversation"));
    assert!(!accepts("agent", "other", &expected, "conversation"));
    assert!(!accepts("agent", "open", &expected, "a\u{80}b"));

    let wrong_slot = StartupOpenResources {
        agent_slot: "other",
        ..expected
    };
    assert!(!accepts("other", "open", &wrong_slot, "conversation"));
    for observed in [
        StartupOpenResources {
            worktree_path: "other-tree",
            ..expected
        },
        StartupOpenResources {
            branch: "other-branch",
            ..expected
        },
        StartupOpenResources {
            base_commit: "other-base",
            ..expected
        },
        StartupOpenResources {
            home: "other-home",
            ..expected
        },
    ] {
        assert!(!accepts("agent", "open", &observed, "conversation"));
    }
}

#[test]
fn agent_worker_checks_every_operation_and_status() {
    use AgentStatus::*;
    use AgentWorkerRoute::*;
    use MajorOpKind::*;

    for (kind, expected) in [
        (StartAgent, Some((Starting, Startup))),
        (StopAgent, Some((Stopping, Stop))),
        (RestartAgent, Some((Restarting, Control))),
        (DeleteAgent, Some((Deleting, Control))),
        (Turn, None),
        (CreateWorkspace, None),
        (RemoveWorkspace, None),
        (ClaimPreparedSandbox, None),
        (ProvisionSandbox, None),
        (PauseSandbox, None),
        (ReviveSandbox, None),
        (UpdateSandboxImage, None),
        (RetireSandbox, None),
    ] {
        for status in [
            Starting,
            Ready,
            Working,
            WaitingApproval,
            Paused,
            Stopping,
            Stopped,
            Restarting,
            Deleting,
            Failed,
            Deleted,
        ] {
            let expected = expected.filter(|(required, _)| *required == status);
            assert_eq!(
                agent_worker_route(kind, status),
                expected.map(|(_, route)| route)
            );
            assert_eq!(
                agent_worker_status_matches(kind, status),
                expected.is_some()
            );
        }
    }
}

#[test]
fn agent_stop_requires_ready_or_removing_workspace() {
    for (status, allowed) in [
        (None, false),
        (Some(WorkspaceStatus::Preparing), false),
        (Some(WorkspaceStatus::Ready), true),
        (Some(WorkspaceStatus::Removing), true),
        (Some(WorkspaceStatus::Failed), false),
        (Some(WorkspaceStatus::Removed), false),
    ] {
        assert_eq!(agent_stop_workspace(status), allowed);
    }
}

#[test]
fn startup_inspection_confirms_only_a_new_executing_fence() {
    let admitted = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        100,
    )
    .unwrap();
    assert!(!startup_inspection_needs_confirmation(admitted.observe()));
    let mut successor = admitted.take_over("successor".into(), 200).unwrap();
    assert!(startup_inspection_needs_confirmation(successor.observe()));
    let mut older = successor.observe();
    older.fence = older.origin - 1;
    assert!(!startup_inspection_needs_confirmation(older));
    successor.phase = OpExecPhase::FencingRollback;
    assert!(!startup_inspection_needs_confirmation(successor.observe()));
}

#[test]
fn startup_inspection_records_failures_and_confirms_successful_takeovers() {
    let mut original = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        100,
    )
    .unwrap();
    let success = Ok::<u8, u8>(3);
    let refusal = Err::<u8, u8>(4);
    for (phase, record_startup, confirm_successor) in [
        (OpExecPhase::Executing, true, true),
        (OpExecPhase::FencingRollback, false, false),
    ] {
        original.phase = phase;
        let successor = original.take_over("successor".into(), 200).unwrap();
        for reply in [&success, &refusal] {
            assert_eq!(
                startup_inspection_completion(original.observe(), reply),
                StartupInspectionCompletion {
                    record_startup,
                    confirm_handoff: false,
                },
            );
            let mut older = successor.observe();
            older.fence = older.origin - 1;
            assert_eq!(
                startup_inspection_completion(older, reply),
                StartupInspectionCompletion {
                    record_startup,
                    confirm_handoff: false,
                },
            );
        }
        assert_eq!(
            startup_inspection_completion(successor.observe(), &success),
            StartupInspectionCompletion {
                record_startup,
                confirm_handoff: confirm_successor,
            },
        );
        assert_eq!(
            startup_inspection_completion(successor.observe(), &refusal),
            StartupInspectionCompletion {
                record_startup,
                confirm_handoff: false,
            },
        );
    }
}

#[test]
fn startup_successor_fence_comes_from_the_retained_lease() {
    let mut original = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        100,
    )
    .unwrap();
    assert!(!startup_lease_is_successor(&original.observe()));
    original.phase = OpExecPhase::FencingRollback;
    assert!(!startup_lease_is_successor(&original.observe()));
    let successor = original.take_over("successor".into(), 200).unwrap();
    assert!(startup_lease_is_successor(&successor.observe()));
}

#[test]
fn direct_open_confirms_only_a_successful_successor() {
    let mut original = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        100,
    )
    .unwrap();
    let success = Ok::<u8, u8>(3);
    let failed = Err::<u8, u8>(4);
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        original.phase = phase;
        let successor = original.take_over("successor".into(), 200).unwrap();
        assert!(!startup_direct_confirmation(&original.observe(), &success));
        assert!(!startup_direct_confirmation(&original.observe(), &failed));
        assert!(startup_direct_confirmation(&successor.observe(), &success));
        assert!(!startup_direct_confirmation(&successor.observe(), &failed));
    }
}

#[test]
fn workspace_wait_retry_keeps_equal_and_unreadable_revisions() {
    for (observed, retained, superseded) in [
        (None, u64::MAX, true),
        (Some(0), 0, false),
        (Some(7), 8, false),
        (Some(8), 8, false),
        (Some(9), 8, true),
        (Some(u64::MAX), u64::MAX - 1, true),
        (Some(u64::MAX), u64::MAX, false),
    ] {
        assert_eq!(
            workspace_wait_retry_is_superseded(Ok::<_, &str>(observed), retained),
            Ok(superseded),
        );
    }
    let unavailable = Err("the Agent read timed out");
    assert_eq!(
        workspace_wait_retry_is_superseded(unavailable, 8),
        Err("the Agent read timed out"),
    );
}

#[test]
fn skill_claim_requires_the_exact_agent_parent_origin_and_lease() {
    use cma_sandbox_domain::status::AgentStatus;
    use cma_types::{AgentId, SandboxId};

    let agent = AgentId("agent".into());
    let sandbox = SandboxId("sandbox".into());
    let other_agent = AgentId("other-agent".into());
    let other_sandbox = SandboxId("other-sandbox".into());
    let requested = AcquisitionPlacement {
        agent: &agent,
        sandbox: &sandbox,
    };
    let numbered_lease = 23u64;
    let pending_origin = 7u64;
    let origin = Some(&pending_origin);
    let work_lease = Some(("member", 1));
    let ready = AgentStatus::Ready;

    for fence in [1, u64::MAX] {
        assert!(skill_claim_lineage_matches(
            requested,
            requested,
            ready,
            None::<&u64>,
            origin,
            Some(("member", fence)),
            "member",
        ));
    }

    let wrong_agent = AcquisitionPlacement {
        agent: &other_agent,
        ..requested
    };
    let wrong_sandbox = AcquisitionPlacement {
        sandbox: &other_sandbox,
        ..requested
    };
    for (label, observed, status, numbered, pending, lease) in [
        (
            "foreign Agent",
            wrong_agent,
            ready,
            None,
            origin,
            work_lease,
        ),
        (
            "foreign Sandbox",
            wrong_sandbox,
            ready,
            None,
            origin,
            work_lease,
        ),
        (
            "starting Agent",
            requested,
            AgentStatus::Starting,
            None,
            origin,
            work_lease,
        ),
        (
            "numbered lease",
            requested,
            ready,
            Some(&numbered_lease),
            origin,
            work_lease,
        ),
        ("missing origin", requested, ready, None, None, work_lease),
        ("missing work lease", requested, ready, None, origin, None),
        (
            "foreign holder",
            requested,
            ready,
            None,
            origin,
            Some(("other-member", 1)),
        ),
        (
            "zero fence",
            requested,
            ready,
            None,
            origin,
            Some(("member", 0)),
        ),
    ] {
        assert!(
            !skill_claim_lineage_matches(
                requested, observed, status, numbered, pending, lease, "member",
            ),
            "{label}",
        );
    }
}

#[test]
fn acquired_agent_custody_requires_original_placement_and_scoped_owner() {
    use cma_types::{AgentId, SandboxId};

    let agent = AgentId("agent".into());
    let sandbox = SandboxId("sandbox".into());
    let foreign_agent = AgentId("other".into());
    let foreign_sandbox = SandboxId("different".into());
    let placement = AcquisitionPlacement {
        agent: &agent,
        sandbox: &sandbox,
    };
    let wrong_agent = AcquisitionPlacement {
        agent: &foreign_agent,
        ..placement
    };
    let wrong_sandbox = AcquisitionPlacement {
        sandbox: &foreign_sandbox,
        ..placement
    };
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: u32::MAX,
        buckets: &[],
        placement_revision: 8,
    };
    let owner = OwnerIdentity {
        agent_id: "agent",
        instance_id: "member",
        epoch: 0,
        protocol: u32::MAX,
    };
    for (captured, token, accepted) in [
        (Some(placement), owner, true),
        (None, owner, false),
        (Some(wrong_agent), owner, false),
        (Some(wrong_sandbox), owner, false),
        (
            Some(placement),
            OwnerIdentity {
                agent_id: "other",
                ..owner
            },
            false,
        ),
        (
            Some(placement),
            OwnerIdentity {
                instance_id: "other",
                ..owner
            },
            false,
        ),
        (
            Some(placement),
            OwnerIdentity {
                protocol: u32::MAX - 1,
                ..owner
            },
            false,
        ),
    ] {
        assert_eq!(
            acquired_agent_custody_matches(placement, captured, token, &scope),
            accepted
        );
    }
}

#[test]
fn running_agent_requires_the_current_owner_protocol_and_bucket() {
    let original = OwnerIdentity {
        agent_id: "agent",
        instance_id: "member",
        epoch: 8,
        protocol: 3,
    };
    let other_member = OwnerIdentity {
        instance_id: "other",
        ..original
    };
    let other_protocol = OwnerIdentity {
        protocol: 4,
        ..original
    };
    let other_member_and_protocol = OwnerIdentity {
        protocol: 4,
        ..other_member
    };
    let scopes: &[&[u16]] = &[&[], &[2], &[2, 3], &[3, 2, 3], &[4, 3, 2]];

    for placement_revision in [7, 8, 9] {
        for &buckets in scopes {
            let scope = WorkScope {
                member_instance_id: original.instance_id,
                protocol: original.protocol,
                buckets,
                placement_revision,
            };
            for owner in [
                original,
                other_member,
                other_protocol,
                other_member_and_protocol,
            ] {
                for (recorded, canonical) in [(2, 2), (3, 3), (4, 4), (2, 3)] {
                    let previous = scope.member_instance_id == owner.instance_id
                        && scope.protocol == owner.protocol
                        && recorded == canonical
                        && scope.buckets.binary_search(&recorded).is_ok();
                    assert_eq!(
                        running_agent_custody_matches(&scope, owner, recorded, canonical),
                        previous,
                    );
                }
            }
        }
    }
}

#[test]
fn acquisition_requires_both_captured_placement_ids() {
    use cma_types::{AgentId, SandboxId};

    let agent = AgentId("agent".into());
    let sandbox = SandboxId("sandbox".into());
    let foreign_agent = AgentId("foreign-agent".into());
    let foreign_sandbox = SandboxId("foreign-sandbox".into());
    let requested = AcquisitionPlacement {
        agent: &agent,
        sandbox: &sandbox,
    };
    assert!(acquisition_placement_matches(requested, Some(requested)));
    assert!(!acquisition_placement_matches(requested, None));
    let wrong_agent = AcquisitionPlacement {
        agent: &foreign_agent,
        ..requested
    };
    assert!(!acquisition_placement_matches(requested, Some(wrong_agent)));
    let wrong_parent = AcquisitionPlacement {
        sandbox: &foreign_sandbox,
        ..requested
    };
    assert!(!acquisition_placement_matches(
        requested,
        Some(wrong_parent)
    ));
}

#[test]
fn ready_retains_only_the_exact_open_acknowledgement() {
    let target = QuiescenceTarget::AgentSlot {
        runtime_id: "runtime".into(),
        boot_id: "boot".into(),
        slot: "agent".into(),
        authority_fence: 9,
    };
    let expected = PreparedAgentResources {
        agent_id: AgentSlot("agent".into()),
        worktree_path: "/home/cma/worktree".into(),
        branch: "cma/worktree".into(),
        base_commit: "resolved-base".into(),
        home: "/home/cma/agent".into(),
    };
    let reply = OpenAgentCompleteResponse::new(
        9,
        OpenAgentCompleteReceipt {
            rt_op_id: "original-open".into(),
            resources: expected.clone(),
            conversation_id: ConversationId::new("café"),
        },
    );
    let verify = |target: &QuiescenceTarget, reply: &OpenAgentCompleteResponse| {
        startup_open_ready_from_response(
            target,
            "original-open",
            &expected,
            reply,
            "pinned-digest",
            17,
        )
    };
    assert_eq!(
        verify(&target, &reply),
        Some(AgentStartupReady {
            agent_id: AgentId("agent".into()),
            effect_key: "original-open".into(),
            open_request_sha256: "pinned-digest".into(),
            authority_fence: 9,
            runtime_generation: 17,
            conversation_id: "café".into(),
            worktree_path: "/home/cma/worktree".into(),
            worktree_branch: "cma/worktree".into(),
            worktree_base_commit: "resolved-base".into(),
        })
    );

    for fence in [8, 10] {
        let mut foreign = reply.clone();
        foreign.authority_fence = fence;
        assert_eq!(verify(&target, &foreign), None);
    }
    let changes: [fn(&mut OpenAgentCompleteReceipt); 7] = [
        |receipt| receipt.rt_op_id = "other-open".into(),
        |receipt| receipt.resources.agent_id = AgentSlot("other-agent".into()),
        |receipt| receipt.resources.worktree_path = "/other-tree".into(),
        |receipt| receipt.resources.branch = "other-branch".into(),
        |receipt| receipt.resources.base_commit = "other-base".into(),
        |receipt| receipt.resources.home = "/other-home".into(),
        |receipt| receipt.conversation_id = ConversationId::new("café "),
    ];
    for change in changes {
        let mut foreign = reply.clone();
        change(&mut foreign.receipt);
        assert_eq!(verify(&target, &foreign), None);
    }
    let other_target = QuiescenceTarget::RetainedRuntime {
        runtime_id: "runtime".into(),
        boot_id: "boot".into(),
        home_identity: "home".into(),
    };
    assert_eq!(verify(&other_target, &reply), None);
}

#[test]
fn startup_notice_reply_requires_the_dispatched_open_key_and_fence() {
    use cma_runtime_wire::fenced::{FencedReceipt, FencedRequest};
    use cma_runtime_wire::wire::v4::{
        OpenAgentSignInNotice, ReadOpenAgentNoticePayload, ReadOpenAgentNoticeReceipt,
    };
    use cma_runtime_wire::AgentSlot;

    let request = FencedRequest::<_, (), ()>::new(
        9,
        ReadOpenAgentNoticePayload {
            rt_op_id: "open".into(),
            slot: AgentSlot::new("agent"),
        },
    );
    for (fence, key, valid) in [
        (8, "open", false),
        (9, "open", true),
        (10, "open", false),
        (9, "foreign", false),
    ] {
        let reply = FencedReceipt::<_, ()>::new(
            fence,
            ReadOpenAgentNoticeReceipt {
                rt_op_id: key.into(),
                notice: None,
            },
        );
        assert_eq!(
            startup_notice_reply_matches(request.request_identity(), reply.reply_evidence()),
            valid
        );
    }
    let exact = FencedReceipt::<_, ()>::new(
        9,
        ReadOpenAgentNoticeReceipt {
            rt_op_id: "open".into(),
            notice: Some(OpenAgentSignInNotice {
                url: "https://login.example.test/device".into(),
                code: None,
                message: None,
            }),
        },
    );
    assert!(startup_notice_reply_matches(
        request.request_identity(),
        exact.reply_evidence()
    ));
}

#[test]
fn startup_notice_read_selects_only_the_exact_notice() {
    use cma_runtime_wire::fenced::{FencedReceipt, FencedRequest};
    use cma_runtime_wire::wire::v4::{
        OpenAgentSignInNotice, ReadOpenAgentNoticePayload, ReadOpenAgentNoticeReceipt,
    };
    use cma_runtime_wire::AgentSlot;

    let request = FencedRequest::<_, (), ()>::new(
        9,
        ReadOpenAgentNoticePayload {
            rt_op_id: "open".into(),
            slot: AgentSlot::new("agent"),
        },
    );
    let notice = OpenAgentSignInNotice {
        url: "https://login.example.test/device".into(),
        code: Some("sign-in code".into()),
        message: Some("original notice message".into()),
    };
    let cases = [
        (9, "open", None, StartupNoticeRead::Pending),
        (
            9,
            "open",
            Some(notice.clone()),
            StartupNoticeRead::Publish(notice.clone()),
        ),
        (8, "open", None, StartupNoticeRead::InvalidReply),
        (
            10,
            "open",
            Some(notice.clone()),
            StartupNoticeRead::InvalidReply,
        ),
        (9, "foreign", Some(notice), StartupNoticeRead::InvalidReply),
    ];
    for (fence, key, notice, expected) in cases {
        let reply = FencedReceipt::<_, ()>::new(
            fence,
            ReadOpenAgentNoticeReceipt {
                rt_op_id: key.into(),
                notice,
            },
        );
        assert_eq!(
            startup_notice_read(request.request_identity(), reply),
            expected
        );
    }
}

#[test]
fn open_route_preserves_direct_and_sign_in_eligibility() {
    use cma_sandbox_domain::{profiles::sandbox::ModelAccess::*, OpExecPhase::*};
    use StartupOpenRoute::*;

    for (access, phase, route) in [
        (ChronoaiManaged, Executing, TryDirect),
        (ChronoaiManaged, FencingRollback, Inspect),
        (OwnCredentials, Executing, InspectWithNotice),
        (OwnCredentials, FencingRollback, InspectWithNotice),
    ] {
        assert_eq!(startup_open_route(access, phase), route);
    }
}

#[test]
fn open_resource_expectation_retains_admitted_values() {
    use cma_runtime_wire::agent::RuntimeOptions;
    use cma_runtime_wire::wire::v4::PreparedAgentResources;
    use cma_runtime_wire::AgentSlot;

    let options = RuntimeOptions {
        slot: AgentSlot("slot-9".into()),
        working_directory: "/home/tree-é".into(),
        home_directory: "/home/agent".into(),
        ..RuntimeOptions::default()
    };
    let branch = "cma/tree-é-open-7".to_owned();
    assert_eq!(startup_expected_open_resources(None), None);
    assert_eq!(
        startup_expected_open_resources(Some((options.clone(), branch.clone(), None))),
        None,
    );
    for base in ["retained-base", ""] {
        assert_eq!(
            startup_expected_open_resources(Some((
                options.clone(),
                branch.clone(),
                Some(base.into()),
            ))),
            Some(PreparedAgentResources {
                agent_id: AgentSlot("slot-9".into()),
                worktree_path: "/home/tree-é".into(),
                branch: "cma/tree-é-open-7".into(),
                base_commit: base.into(),
                home: "/home/agent".into(),
            }),
        );
    }
}

#[test]
fn startup_open_retries_only_after_successful_hydration() {
    let original = Err::<u64, _>("unknown runtime original".to_owned());
    assert_eq!(
        startup_open_after_hydration(original.clone(), Ok::<(), &str>(())),
        StartupOpenHydration::Retry(original.clone()),
    );
    assert_eq!(
        startup_open_after_hydration(original.clone(), Err("hydration lost custody")),
        StartupOpenHydration::Return(original),
    );
}

#[test]
fn startup_open_continues_without_repeating_a_direct_reply() {
    for (route, poll_notice) in [
        (StartupOpenRoute::TryDirect, false),
        (StartupOpenRoute::Inspect, false),
        (StartupOpenRoute::InspectWithNotice, true),
    ] {
        assert_eq!(
            startup_open_continuation::<Result<u64, &str>>(route, None),
            StartupOpenContinuation::Inspect { poll_notice }
        );
        for reply in [Ok(17), Err("original runtime error")] {
            assert_eq!(
                startup_open_continuation(route, Some(reply)),
                StartupOpenContinuation::UseDirect(reply)
            );
        }
    }
}

#[test]
fn startup_open_replays_payload_before_resolving_skills() {
    let skills = vec!["previous resolution", "keep its order"];
    let empty = Vec::<&str>::new();
    for resolved in [None, Some(&empty), Some(&skills)] {
        assert_eq!(
            startup_open_payload(Some(String::from("original payload")), resolved),
            StartupOpenPayload::Replay(String::from("original payload"))
        );
        let StartupOpenPayload::Build(observed) = startup_open_payload(None::<String>, resolved)
        else {
            panic!("there is no payload to replay");
        };
        assert_eq!(observed, resolved);
        if let (Some(observed), Some(original)) = (observed, resolved) {
            assert!(std::ptr::eq(observed, original));
        }
    }
}

#[test]
fn startup_checkout_retains_the_exact_suffix() {
    let prefix = "agent_worktree_checkout_retained: ";
    for (message, detail) in [
        (
            "agent_worktree_checkout_retained: ordinary detail",
            Some("ordinary detail"),
        ),
        (
            "agent_worktree_checkout_retained: répertoire",
            Some("répertoire"),
        ),
        ("agent_worktree_checkout_retained: ", Some("")),
        ("agent_worktree_checkout_retained:  detail", Some(" detail")),
        ("agent_worktree_checkout_retained:", None),
        ("agent_purge_checkout_retained: detail", None),
        ("wrapped: agent_worktree_checkout_retained: detail", None),
        ("", None),
    ] {
        assert_eq!(
            startup_checkout_detail_offset(message.as_bytes()).map(|offset| &message[offset..]),
            detail
        );
    }
    for (index, original) in prefix.bytes().enumerate() {
        let mut altered = prefix.as_bytes().to_owned();
        altered[index] = original ^ 1;
        assert_eq!(startup_checkout_detail_offset(&altered), None);
    }
}

#[test]
fn startup_open_preserves_each_receipt_and_refusal() {
    type OpenFailure = StartupOpenFailure<u64, i64, String, String, String>;

    for (observed, expected) in [
        (Ok(17), StartupOpenAction::Return(Ok(17))),
        (
            Err(OpenFailure::Effect(TimedError::RetryNativeHomeAt {
                ready_at: 91,
                class: Some("existing class"),
            })),
            StartupOpenAction::Return(Err(TimedError::RetryNativeHomeAt {
                ready_at: 91,
                class: Some("existing class"),
            })),
        ),
        (Err(OpenFailure::StartupHold), StartupOpenAction::RecordHold),
        (
            Err(OpenFailure::Worktree("original checkout refusal".into())),
            StartupOpenAction::RecordWorktree(
                "original checkout refusal".into(),
                TimedError::Fatal,
            ),
        ),
        (
            Err(OpenFailure::Skill("original skill failure".into())),
            StartupOpenAction::RecordSkill("original skill failure".into(), TimedError::Fatal),
        ),
        (
            Err(OpenFailure::StaleFence),
            StartupOpenAction::Stop(Ok(Outcome::StaleFence), TimedError::CustodyLost),
        ),
        (
            Err(OpenFailure::Superseded),
            StartupOpenAction::Stop(Ok(Outcome::Superseded), TimedError::CustodyLost),
        ),
        (
            Err(OpenFailure::Write("unknown write confirmation".into())),
            StartupOpenAction::Stop(
                Err("unknown write confirmation".into()),
                TimedError::CustodyLost,
            ),
        ),
    ] {
        assert_eq!(startup_open_action(observed), expected);
    }
}

#[test]
fn only_custody_refusals_return_idle() {
    for (outcome, refused) in [
        (Outcome::Published, false),
        (Outcome::RolledBack, false),
        (Outcome::RetryScheduled, false),
        (Outcome::AwaitingQuiescence, false),
        (Outcome::StaleFence, true),
        (Outcome::Superseded, true),
    ] {
        assert_eq!(outcome_refuses_custody(outcome), refused);
    }
}

#[test]
fn ready_notifies_on_commit_only() {
    use AgentStartupPublication as Written;
    use StartupReadyAction as Action;

    for (observed, expected) in [
        (Written::Committed, Action::ActivateAndNotify),
        (Written::Replayed, Action::ActivateReplay),
        (Written::StaleFence, Action::StaleFence),
        (Written::Superseded, Action::Superseded),
        (Written::KnownAborted, Action::KnownAborted),
        (Written::Unresolved, Action::Unresolved),
    ] {
        assert_eq!(startup_ready_action(observed), expected);
    }
}

#[test]
fn startup_retry_keeps_the_hold_and_admits_deadline_equality() {
    use StartupRetryAction::{HoldAt, PastDeadline, ScheduleAt};

    for (hold, ready, deadline, expected) in [
        (None, 79, 80, ScheduleAt(79)),
        (None, 80, 80, ScheduleAt(80)),
        (None, 81, 80, PastDeadline),
        (Some(82), 81, 80, HoldAt(82)),
        (None, i64::MIN, i64::MIN, ScheduleAt(i64::MIN)),
        (None, i64::MAX, i64::MIN, PastDeadline),
    ] {
        assert_eq!(startup_retry_action(hold, ready, deadline), expected);
    }
}

#[test]
fn why_startup_failed_selects_the_marker_clock() {
    use cma_operation_runner::fenced_timeout::RollbackCause;
    use StartupRollbackAction::{Conflict, Superseded, Write};
    use StartupRollbackClock::{Executing, ExecutionExpired};

    for (cause, expected) in [
        (None, Superseded),
        (Some(RollbackCause::CreateCredentialExpiry), Conflict),
        (
            Some(RollbackCause::Deadline),
            Write {
                cause: RollbackCause::Deadline,
                clock: ExecutionExpired,
            },
        ),
        (
            Some(RollbackCause::EffectRefused),
            Write {
                cause: RollbackCause::EffectRefused,
                clock: Executing,
            },
        ),
    ] {
        assert_eq!(startup_rollback_action(cause), expected);
    }
}

#[test]
fn worktree_refusal_precedes_skill_on_startup_rollback() {
    use cma_operation_runner::fenced_timeout::RollbackCause::{Deadline, EffectRefused};
    use StartupRollbackEvidence as Evidence;

    assert_eq!(
        startup_rollback_evidence(EffectRefused, Some("retained tree"), Some("skill")),
        Evidence::Worktree("retained tree")
    );
    assert_eq!(
        startup_rollback_evidence(EffectRefused, None::<&str>, Some("skill")),
        Evidence::Skill("skill")
    );
    assert_eq!(
        startup_rollback_evidence(Deadline, Some("retained tree"), Some("skill")),
        Evidence::None
    );
    assert_eq!(
        startup_rollback_evidence::<&str, &str>(EffectRefused, None, None),
        Evidence::None
    );
}

#[test]
fn only_a_new_startup_write_attaches_a_commit_witness() {
    use cma_operation_runner::fenced_timeout::Confirmed;

    for (observed, expected) in [
        (
            Confirmed::Applied(()),
            StartupWrite::Commit {
                value: 7,
                witness: "exact row",
            },
        ),
        (
            Confirmed::Replayed(()),
            StartupWrite::Abort(Confirmed::Replayed(7)),
        ),
        (
            Confirmed::StaleFence,
            StartupWrite::Abort(Confirmed::StaleFence),
        ),
        (
            Confirmed::Superseded,
            StartupWrite::Abort(Confirmed::Superseded),
        ),
    ] {
        assert_eq!(startup_write(observed, 7, "exact row"), expected);
    }
}

#[test]
fn lost_startup_commit_uses_only_its_own_witness() {
    use cma_operation_runner::fenced_timeout::Confirmed;
    use StartupTransaction as Attempt;
    use StartupWriteSettlement as Result;

    for (attempt, expected) in [
        (
            Attempt::Unknown((Confirmed::Applied(17), Some("original witness")), 8),
            Result::Readback("original witness"),
        ),
        (
            Attempt::Unknown((Confirmed::Superseded, None), 8),
            Result::DriverError(8),
        ),
        (
            Attempt::Settled((Confirmed::Replayed(17), Some("unused"))),
            Result::Settled(Confirmed::Replayed(17)),
        ),
        (Attempt::Exhausted(9), Result::DriverError(9)),
        (Attempt::Deadline, Result::Deadline),
    ] {
        assert_eq!(startup_write_settlement(attempt), expected);
    }
}

#[test]
fn purge_keeps_confirmed_finality_and_distinct_custody_refusals() {
    use cma_operation_runner::fenced_timeout::Confirmed;
    use StartupPurgeCompletion as Result;

    for (observed, expected) in [
        (None, Result::Awaiting),
        (Some(Confirmed::Applied(11)), Result::Confirmed(11)),
        (Some(Confirmed::Replayed(17)), Result::Confirmed(17)),
        (
            Some(Confirmed::StaleFence),
            Result::Stop(Outcome::StaleFence),
        ),
        (
            Some(Confirmed::Superseded),
            Result::Stop(Outcome::Superseded),
        ),
    ] {
        assert_eq!(startup_purge_completion(observed), expected);
    }
}

#[test]
fn startup_effect_requires_live_watch_current_scope_and_no_stop() {
    for (scope, stopped, watch, expected) in [
        (true, None, None, false),
        (true, None, Some((79, 80)), true),
        (true, None, Some((80, 80)), false),
        (true, None, Some((81, 80)), false),
        (true, Some(&Outcome::StaleFence), Some((79, 80)), false),
        (false, None, Some((79, 80)), false),
    ] {
        assert_eq!(startup_effect_scope(scope, stopped, watch), expected);
    }
}

#[test]
fn startup_candidate_binds_exact_slot_sandbox_and_member() {
    use cma_operation_runner::fenced_timeout::{OperationContext, OperationResource};
    use cma_types::SandboxId;

    let sandbox = SandboxId("sandbox".into());
    let mut context = OperationContext {
        sandbox_id: sandbox.clone(),
        resource: OperationResource::Agent("agent".into()),
        lease: ActiveOpLease::successor(
            None,
            "startup".into(),
            MajorOpKind::StartAgent,
            "member".into(),
            1,
        )
        .expect("startup lease"),
        owner_epoch: 3,
        runtime_generation: 7,
        attempt: 0,
        quiescence_target: QuiescenceTarget::AgentSlot {
            runtime_id: "runtime".into(),
            boot_id: "boot".into(),
            slot: "agent".into(),
            authority_fence: 5,
        },
    };
    assert!(startup_claim_candidate(
        &context, "agent", &sandbox, "member", 3, "owner", "tree"
    ));
    assert!(!startup_claim_candidate(
        &context,
        "agent",
        &sandbox,
        "wrong member",
        3,
        "owner",
        "tree"
    ));
    assert!(!startup_claim_candidate(
        &context, "agent", &sandbox, "member", 3, "", "tree"
    ));
    assert!(!startup_claim_candidate(
        &context, "agent", &sandbox, "member", 3, "owner", ""
    ));
    assert!(!startup_claim_candidate(
        &context,
        "agent",
        &SandboxId("other".into()),
        "member",
        3,
        "owner",
        "tree"
    ));
    assert!(!startup_claim_candidate(
        &context, "agent", &sandbox, "member", 4, "owner", "tree"
    ));
    context.resource = OperationResource::Agent("other".into());
    assert!(!startup_claim_candidate(
        &context, "agent", &sandbox, "member", 3, "owner", "tree"
    ));
    context.resource = OperationResource::Workspace("agent".into());
    assert!(!startup_claim_candidate(
        &context, "agent", &sandbox, "member", 3, "owner", "tree"
    ));
    context.resource = OperationResource::Agent("agent".into());
    context.quiescence_target = QuiescenceTarget::Allocation {
        allocation_id: "allocation".into(),
        claim: None,
        controller: None,
    };
    assert!(!startup_claim_candidate(
        &context, "agent", &sandbox, "member", 3, "owner", "tree"
    ));
    context.quiescence_target = QuiescenceTarget::AgentSlot {
        runtime_id: "runtime".into(),
        boot_id: "boot".into(),
        slot: "other".into(),
        authority_fence: 5,
    };
    assert!(!startup_claim_candidate(
        &context, "agent", &sandbox, "member", 3, "owner", "tree"
    ));
}

#[test]
fn startup_effect_uses_the_rollback_watch_once_tracked() {
    let executing = Some((79, 80));
    let rollback = Some((80, 80));
    let before = startup_effect_watch(&executing, None);
    assert!(startup_effect_scope::<u8>(true, None, *before));
    let after = startup_effect_watch(&executing, Some(&rollback));
    assert!(!startup_effect_scope::<u8>(true, None, *after));
    let removed = None;
    let after_removal = startup_effect_watch(&executing, Some(&removed));
    assert!(!startup_effect_scope::<u8>(true, None, *after_removal));
}

#[test]
fn ready_store_validates_the_pinned_receipt_without_changing_legacy_memory() {
    let claim = StartupReadyClaim {
        agent_id: "agent",
        open_key: "open",
        write_fence: 17,
        prior_generation: Some(4),
        worktree_path: "worktree",
        worktree_branch: "cma/tree-open",
        workspace_commit: Some("base"),
    };
    let mut receipt = AgentStartupReady {
        agent_id: AgentId("agent".into()),
        effect_key: "open".into(),
        open_request_sha256: "a".repeat(64),
        authority_fence: 17,
        runtime_generation: 5,
        conversation_id: "conversation".into(),
        worktree_path: "worktree".into(),
        worktree_branch: "cma/tree-open".into(),
        worktree_base_commit: "base".into(),
    };
    for base in ["base", ""] {
        assert!(startup_ready_receipt_matches(
            &claim,
            StartupReadyStore::Mongo {
                kind: MajorOpKind::StartAgent,
                phase: OpExecPhase::Executing,
                worktree_base: base,
            },
            &receipt,
        ));
    }
    for (kind, phase, worktree_base) in [
        (MajorOpKind::StartAgent, OpExecPhase::Executing, "foreign"),
        (
            MajorOpKind::StartAgent,
            OpExecPhase::FencingRollback,
            "base",
        ),
        (MajorOpKind::RestartAgent, OpExecPhase::Executing, "base"),
    ] {
        assert!(!startup_ready_receipt_matches(
            &claim,
            StartupReadyStore::Mongo {
                kind,
                phase,
                worktree_base
            },
            &receipt,
        ));
    }
    assert!(startup_ready_receipt_matches(
        &claim,
        StartupReadyStore::Memory,
        &receipt
    ));
    receipt.authority_fence += 1;
    assert!(!startup_ready_receipt_matches(
        &claim,
        StartupReadyStore::Memory,
        &receipt
    ));
    receipt.authority_fence -= 1;
    receipt.open_request_sha256 = "A".repeat(64);
    assert!(!startup_ready_receipt_matches(
        &claim,
        StartupReadyStore::Memory,
        &receipt
    ));
    receipt.open_request_sha256 = "a".repeat(64);
    receipt.runtime_generation += 1;
    assert!(!startup_ready_receipt_matches(
        &claim,
        StartupReadyStore::Memory,
        &receipt
    ));
}

#[test]
fn ready_effect_rechecks_custody_and_activates_only_after_publication() {
    use StartupReadyEffect as Effect;
    let receiver = 31u16;
    let started = 35u16;
    let mut facts = StartupReadyEffects {
        before_staging: false,
        staged: None,
        after_staging: None,
        publication: None,
    };
    assert!(matches!(
        startup_ready_effect(&facts),
        Effect::Finish(StartupReadyAction::Superseded, None)
    ));
    facts.before_staging = true;
    assert!(matches!(
        startup_ready_effect(&facts),
        Effect::StageReceiver
    ));
    facts.staged = Some(Some(&receiver));
    assert!(matches!(startup_ready_effect(&facts), Effect::CheckCustody));
    facts.after_staging = Some(false);
    assert!(matches!(
        startup_ready_effect(&facts),
        Effect::Finish(StartupReadyAction::Superseded, None)
    ));
    facts.after_staging = Some(true);
    assert!(matches!(startup_ready_effect(&facts), Effect::PublishReady));
    facts.publication = Some((AgentStartupPublication::Committed, &started));
    assert!(matches!(
        startup_ready_effect(&facts),
        Effect::Commit(Some(&31), &35)
    ));
    facts.publication = Some((AgentStartupPublication::Replayed, &started));
    assert!(matches!(
        startup_ready_effect(&facts),
        Effect::Finish(StartupReadyAction::ActivateReplay, Some(&31))
    ));
    facts.publication = Some((AgentStartupPublication::Unresolved, &started));
    assert!(matches!(
        startup_ready_effect(&facts),
        Effect::Finish(StartupReadyAction::Unresolved, None)
    ));
    facts.staged = Some(None);
    facts.publication = None;
    assert!(matches!(startup_ready_effect(&facts), Effect::PublishReady));
}

#[test]
fn stored_rollback_cause_precedes_a_fresh_request() {
    use cma_operation_runner::fenced_timeout::RollbackCause;
    let stored = StoredStartupRollback {
        cause: RollbackCause::Deadline,
        scope_current: true,
    };
    for requested in [
        None,
        Some(RollbackCause::EffectRefused),
        Some(RollbackCause::CreateCredentialExpiry),
    ] {
        assert_eq!(
            startup_rollback_marker(Some(stored), requested),
            StartupRollbackMarker::Existing(RollbackCause::Deadline)
        );
        assert_eq!(
            startup_rollback_marker(
                Some(StoredStartupRollback {
                    scope_current: false,
                    ..stored
                }),
                requested
            ),
            StartupRollbackMarker::Superseded
        );
    }
    assert_eq!(
        startup_rollback_marker(None, Some(RollbackCause::CreateCredentialExpiry)),
        StartupRollbackMarker::Conflict
    );
    assert_eq!(
        startup_rollback_marker(None, Some(RollbackCause::EffectRefused)),
        StartupRollbackMarker::Fresh {
            cause: RollbackCause::EffectRefused,
            clock: StartupRollbackClock::Executing
        }
    );
}

#[test]
fn startup_store_context_requires_the_live_numbered_claim() {
    let lease = ActiveOpLease::successor(
        None,
        "open".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        100,
    )
    .unwrap();
    let claim = lease.observe();
    let mut changed_id = lease.observe();
    changed_id.id = "other";
    let mut changed_fence = lease.observe();
    changed_fence.fence += 1;
    for (current, resource, observed, epoch, expected) in [
        (true, "agent", &claim, Some(7), true),
        (false, "agent", &claim, Some(7), false),
        (true, "other-agent", &claim, Some(7), false),
        (true, "agent", &changed_id, Some(7), false),
        (true, "agent", &changed_fence, Some(7), false),
        (true, "agent", &claim, Some(8), false),
        (true, "agent", &claim, None, false),
    ] {
        assert_eq!(
            startup_store_context_matches(current, resource, observed, 7, "agent", &claim, epoch),
            expected
        );
    }
}

#[test]
fn startup_store_owner_requires_the_live_claimed_member() {
    let lease = ActiveOpLease::successor(
        None,
        "open".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        100,
    )
    .unwrap();
    let claim = lease.observe();
    let owner = OwnerIdentity {
        agent_id: "agent",
        instance_id: claim.owner,
        epoch: 7,
        protocol: 4,
    };
    for (current, token, epoch, expected) in [
        (true, owner, Some(7), true),
        (false, owner, Some(7), false),
        (
            true,
            OwnerIdentity {
                agent_id: "other-agent",
                ..owner
            },
            Some(7),
            false,
        ),
        (
            true,
            OwnerIdentity {
                instance_id: "other-member",
                ..owner
            },
            Some(7),
            false,
        ),
        (true, OwnerIdentity { epoch: 8, ..owner }, Some(7), false),
        (true, owner, None, false),
    ] {
        assert_eq!(
            startup_store_owner_matches(current, token, "agent", &claim, epoch),
            expected
        );
    }
}

#[test]
fn startup_owner_write_requires_current_authority() {
    use cma_operation_runner::fenced_timeout::Confirmed;

    for (observed, expected) in [
        (
            StartupOwnerWrite::Written {
                authority_current: true,
            },
            Ok(Confirmed::Applied(())),
        ),
        (
            StartupOwnerWrite::Written {
                authority_current: false,
            },
            Ok(Confirmed::Superseded),
        ),
        (StartupOwnerWrite::Conflict, Ok(Confirmed::Superseded)),
        (
            StartupOwnerWrite::Failed("original fence write error"),
            Err("original fence write error"),
        ),
    ] {
        assert_eq!(startup_owner_write_confirmation(observed), expected);
    }
}

#[test]
fn memory_startup_due_accepts_clock_equality_and_requires_original_placement() {
    let candidate = MemoryStartupCandidate {
        sandbox: "sandbox",
        retry_revision: Some(7),
    };
    let row = || MemoryStartupDue {
        sandbox: "sandbox",
        revision: 7,
        status: AgentStatus::Starting,
        stop: None::<&()>,
        ready_at: "t0",
        lease_until_ms: Some(5),
    };
    let due = |row| memory_startup_due(Some(&candidate), row, "t0", 5);
    assert!(due(row()));
    assert!(!due(MemoryStartupDue {
        sandbox: "other",
        ..row()
    }));
    assert!(!due(MemoryStartupDue {
        revision: 6,
        ..row()
    }));
    assert!(!due(MemoryStartupDue {
        status: AgentStatus::Ready,
        ..row()
    }));
    assert!(!due(MemoryStartupDue {
        stop: Some(&()),
        ..row()
    }));
    assert!(!due(MemoryStartupDue {
        ready_at: "t1",
        ..row()
    }));
    assert!(!due(MemoryStartupDue {
        lease_until_ms: Some(6),
        ..row()
    }));
    assert!(!due(MemoryStartupDue {
        lease_until_ms: None,
        ..row()
    }));
}

#[test]
fn memory_startup_lease_keeps_epoch_and_first_budget_rules() {
    let stored = |holder: &str| {
        ActiveOpLease::successor(
            None,
            "start".into(),
            MajorOpKind::StartAgent,
            holder.into(),
            100,
        )
        .unwrap()
    };
    let unclaimed = stored("unclaimed");
    let member = stored("member");
    let foreign = stored("foreign");
    let choose = |lease, recorded, requested, base| {
        memory_startup_lease(lease, recorded, requested, "member", "unclaimed", base)
    };
    assert_eq!(
        choose(Some(&unclaimed), Some(2), Some(2), "base"),
        MemoryStartupLease::Assign {
            previous: &unclaimed,
            retained_deadline: Some(60_100)
        }
    );
    assert_eq!(
        choose(Some(&unclaimed), None, None, ""),
        MemoryStartupLease::Assign {
            previous: &unclaimed,
            retained_deadline: None
        }
    );
    assert_eq!(
        choose(Some(&unclaimed), Some(2), Some(1), "base"),
        MemoryStartupLease::Refuse
    );
    assert_eq!(
        choose(Some(&unclaimed), Some(2), None, "base"),
        MemoryStartupLease::Refuse
    );
    assert_eq!(
        choose(Some(&member), None, Some(1), ""),
        MemoryStartupLease::Reacquire(&member)
    );
    assert_eq!(
        choose(Some(&foreign), Some(2), Some(3), ""),
        MemoryStartupLease::TakeOver(&foreign)
    );
    assert_eq!(choose(None, None, None, ""), MemoryStartupLease::Refuse);
}

#[test]
fn memory_startup_checkout_writes_only_the_first_exact_base() {
    assert_eq!(
        memory_startup_checkout("pinned", u64::MAX, "resolved"),
        MemoryStartupCheckout::Retained
    );
    assert_eq!(
        memory_startup_checkout("", u64::MAX - 1, "resolved"),
        MemoryStartupCheckout::Materialize {
            base: "resolved",
            revision: u64::MAX
        }
    );
    assert_eq!(
        memory_startup_checkout("", u64::MAX, "resolved"),
        MemoryStartupCheckout::Exhausted
    );
}

#[test]
fn startup_open_material_refuses_invalid_origin_only_while_executing() {
    let lease = ActiveOpLease::successor(
        None,
        "start".into(),
        MajorOpKind::StartAgent,
        "first".into(),
        100,
    )
    .unwrap();
    assert_eq!(
        startup_open_lease(&lease.observe()),
        StartupOpenLease::Executing(1)
    );
    let successor = lease.take_over("replacement".into(), 200).unwrap();
    let mut observed = successor.observe();
    assert_eq!(
        startup_open_lease(&observed),
        StartupOpenLease::Executing(1)
    );
    observed.origin = 0;
    assert_eq!(
        startup_open_lease(&observed),
        StartupOpenLease::InvalidOrigin
    );
    observed.origin = 3;
    assert_eq!(
        startup_open_lease(&observed),
        StartupOpenLease::InvalidOrigin
    );
    observed.phase = OpExecPhase::FencingRollback;
    assert_eq!(startup_open_lease(&observed), StartupOpenLease::Dormant);
}

#[test]
fn ready_replay_requires_the_exact_published_agent() {
    let expected = StartupPublishedIdentity {
        created_at: "created",
        owner: "owner",
        worktree: "tree",
        conversation: "conversation",
        generation: 7,
    };
    let current = StartupPublishedAgent {
        status: AgentStatus::Ready,
        created_at: expected.created_at,
        owner: expected.owner,
        worktree: expected.worktree,
        conversation: Some(expected.conversation),
        generation: Some(expected.generation),
    };
    let accepts = |observed| startup_published_identity_matches(observed, expected);
    assert!(accepts(Some(current)));
    for status in [AgentStatus::Working, AgentStatus::WaitingApproval] {
        assert!(accepts(Some(StartupPublishedAgent { status, ..current })));
    }
    assert!(!accepts(None));
    for changed in [
        StartupPublishedAgent {
            status: AgentStatus::Starting,
            ..current
        },
        StartupPublishedAgent {
            status: AgentStatus::Stopped,
            ..current
        },
        StartupPublishedAgent {
            created_at: "other",
            ..current
        },
        StartupPublishedAgent {
            owner: "other",
            ..current
        },
        StartupPublishedAgent {
            worktree: "other",
            ..current
        },
        StartupPublishedAgent {
            conversation: Some("other"),
            ..current
        },
        StartupPublishedAgent {
            conversation: None,
            ..current
        },
        StartupPublishedAgent {
            generation: Some(8),
            ..current
        },
        StartupPublishedAgent {
            generation: None,
            ..current
        },
    ] {
        assert!(!accepts(Some(changed)));
    }
}

#[test]
fn ready_replay_indexes_only_an_existing_positive_log_sequence() {
    assert_eq!(memory_ready_log_index(1, 2), Some(0));
    assert_eq!(memory_ready_log_index(2, 2), Some(1));
    assert_eq!(memory_ready_log_index(0, 2), None);
    assert_eq!(memory_ready_log_index(3, 2), None);
    assert_eq!(memory_ready_log_index(1, 0), None);
    assert_eq!(memory_ready_log_index(u64::MAX, 2), None);
}
