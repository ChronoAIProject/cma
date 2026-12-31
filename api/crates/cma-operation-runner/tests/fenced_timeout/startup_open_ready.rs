use cma_operation_runner::fenced_timeout::{startup_open_ready_from_response, QuiescenceTarget};
use cma_runtime_wire::wire::v4::{
    OpenAgentCompleteReceipt, OpenAgentCompleteResponse, PreparedAgentResources,
};
use cma_runtime_wire::{AgentSlot, ConversationId};
use cma_sandbox_domain::agent_startup_ready::AgentStartupReady;
use cma_types::AgentId;

#[test]
fn open_resource_expectation_retains_admitted_values() {
    use cma_operation_runner::fenced_timeout::startup_expected_open_resources;
    use cma_runtime_wire::agent::RuntimeOptions;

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
fn open_route_preserves_direct_and_sign_in_eligibility() {
    use cma_operation_runner::fenced_timeout::{startup_open_route, StartupOpenRoute::*};
    use cma_sandbox_domain::{profiles::sandbox::ModelAccess::*, OpExecPhase::*};

    for (access, phase, route) in [
        (ChronoaiManaged, Executing, TryDirect),
        (ChronoaiManaged, FencingRollback, Inspect),
        (OwnCredentials, Executing, InspectWithNotice),
        (OwnCredentials, FencingRollback, InspectWithNotice),
    ] {
        assert_eq!(startup_open_route(access, phase), route);
    }
}
