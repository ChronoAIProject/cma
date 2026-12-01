use super::prepared_open_ready_tests::{ready, validate};
use super::*;
use crate::sandbox::agent_work::OriginalOpenReceipt;

#[test]
fn prepared_replay_requires_the_pinned_home_and_resolved_empty_skills() {
    let (current, tree, mutation, proof) = ready();
    assert_eq!(validate(&current, &tree, &mutation, &proof), Ok(()));
    let mut unresolved = current.clone();
    unresolved.work.resolved_skills = None;
    assert_eq!(
        validate(&unresolved, &tree, &mutation, &proof),
        Err(SandboxStoreError::Conflict)
    );
    let mut foreign = current.clone();
    foreign.work.warm_conversation_id = Some("different-preparation".into());
    assert_eq!(
        validate(&foreign, &tree, &mutation, &proof),
        Err(SandboxStoreError::Conflict)
    );
    let mut manual = current;
    manual.origin = AgentOrigin::Manual;
    assert_eq!(
        validate(&manual, &tree, &mutation, &proof),
        Err(SandboxStoreError::Conflict)
    );
}

#[test]
fn prepared_replay_preserves_the_exact_effect_through_custody_takeover() {
    let (mut current, tree, prior, mut proof) = ready();
    let incumbent = current.operation_lease().unwrap().clone();
    let takeover = incumbent
        .take_over(
            "replacement".into(),
            i64::try_from(crate::seconds_from_rfc3339(AT).unwrap()).unwrap() * 1_000 - 1,
        )
        .unwrap();
    assert_eq!(takeover.op_fence, incumbent.op_fence + 1);
    assert_eq!(takeover.originating_fence(), incumbent.originating_fence());
    assert_eq!(
        takeover
            .effect_keys(current.id.as_str())
            .supervisor_operation_key("open_agent_complete")
            .as_str(),
        proof.effect_key
    );
    current.hydrate_operation_lease(Some(takeover.clone()));
    assert_eq!(
        validate(&current, &tree, &prior, &proof),
        Err(SandboxStoreError::Conflict)
    );

    let mut replay = prior;
    replay.holder.clone_from(&takeover.owner_member);
    replay.fence = takeover.op_fence;
    replay.agent.hydrate_operation_fence(takeover.op_fence);
    proof.authority_fence = takeover.op_fence;
    assert_eq!(validate(&current, &tree, &replay, &proof), Ok(()));
    assert_eq!(
        replay.agent.work.original_open,
        OriginalOpenReceipt::from_startup(
            takeover.op_id.clone(),
            takeover.originating_fence(),
            &proof,
            AT.into(),
        )
    );
    proof.authority_fence = incumbent.op_fence;
    assert_eq!(
        validate(&current, &tree, &replay, &proof),
        Err(SandboxStoreError::Conflict)
    );
}

#[test]
fn prepared_replay_cannot_publish_a_partial_or_unordered_result() {
    let (current, tree, mutation, proof) = ready();
    assert_eq!(validate(&current, &tree, &mutation, &proof), Ok(()));
    for case in [
        "duplicated-log",
        "reversed-logs",
        "worktree-only",
        "missing-digest",
        "changed-base",
        "rewritten-predecessor",
    ] {
        let mut forged = mutation.clone();
        let mut wrong_proof = proof.clone();
        match case {
            "duplicated-log" => forged.agent_logs.push(forged.agent_logs[0].clone()),
            "reversed-logs" => forged.agent_logs.reverse(),
            "worktree-only" => forged.agent.conversation.conversation_id = None,
            "missing-digest" => wrong_proof.open_request_sha256.clear(),
            "changed-base" => {
                forged.worktree.as_mut().unwrap().worktree.base_commit = "b".repeat(40)
            }
            "rewritten-predecessor" => forged.expected_agent_revision += 1,
            _ => unreachable!(),
        }
        assert_eq!(
            validate(&current, &tree, &forged, &wrong_proof),
            Err(SandboxStoreError::Conflict),
            "{case}"
        );
    }
    for status in [AgentStatus::Stopping, AgentStatus::Deleting] {
        let mut preempted = current.clone();
        preempted.status = status;
        assert_eq!(
            validate(&preempted, &tree, &mutation, &proof),
            Err(SandboxStoreError::Conflict)
        );
    }
}

#[test]
fn prepared_resources_receipt_binds_both_artifacts_to_the_same_runtime_and_custody() {
    use crate::sandbox::store::PreparedAgentOpenContext;
    use crate::sandbox::SandboxHome;
    use layer3_adapter::wire::v4::{
        AgentProcessPlan, AgentResourcePlan, CredentialPlan, MutationProvenance,
        PrepareAgentResourcesPayload, PrepareAgentResourcesReceipt, PrepareAgentResourcesRequest,
        PrepareAgentResourcesResponse, PreparedAgentResources, RuntimeIdentity, WorktreeTarget,
    };
    use layer3_adapter::{
        AgentSlot, ConversationId, HomeVolumePolicy, HomeVolumeReceipt, RuntimeCredential,
    };

    let (current, tree, _, _) = ready();
    let lease = current.operation_lease().unwrap();
    let mut sandbox = crate::sandbox::lifecycle_test_support::sandbox();
    sandbox.id = current.sandbox_id.clone();
    sandbox.owner = current.owner.clone();
    let binding = sandbox.runtime.as_mut().unwrap();
    binding.provision_generation = Some(1);
    binding.boot_id = Some("fixture-boot".into());
    let mut home = SandboxHome::reserve(
        &sandbox.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture".into(),
            capacity_gib: 64,
            template_name: "fixture".into(),
            template_generation: "fixture".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-home".into(),
        storage_generation: "1".into(),
    })
    .unwrap();
    let home_identity = home.attachment().unwrap().identity().unwrap();
    sandbox.lifecycle.runtime_generation_high_water = 1;
    sandbox.lifecycle.home = Some(Box::new(home));
    let mut workspace = crate::sandbox::tests::workspace();
    workspace.id = current.workspace_id.clone();
    workspace.sandbox_id = sandbox.id.clone();
    workspace.owner = current.owner.clone();
    workspace.resolved_commit = Some(tree.base_commit.clone());
    let context = PreparedAgentOpenContext {
        sandbox,
        workspace,
        worktree: tree,
    };
    let effect_key = lease
        .effect_keys(current.id.as_str())
        .supervisor_operation_key("prepare_agent_resources")
        .to_string();
    let slot = AgentSlot::new(current.id.as_str());
    let conversation_id = ConversationId::new(current.work.warm_conversation_id.clone().unwrap());
    let request = PrepareAgentResourcesRequest::new_v4(
        lease.op_fence,
        PrepareAgentResourcesPayload {
            rt_op_id: effect_key.clone(),
            credential: CredentialPlan {
                value: RuntimeCredential::new("fixture-value"),
                custody_generation: Some(1),
                github_route: None,
            },
            resources: AgentResourcePlan {
                agent_id: slot.clone(),
                worktree: WorktreeTarget {
                    workspace: context.workspace.name.clone(),
                    name: context.worktree.name.clone(),
                },
                base: context.worktree.base_commit.clone(),
                files: vec![],
                symlinks: vec![],
                skills: vec![],
            },
            conversation_id: conversation_id.clone(),
            launch: AgentProcessPlan {
                program: "fixture-agent".into(),
                args: vec![],
                env: Default::default(),
            },
        },
        MutationProvenance {
            originating_fence: lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: current.sandbox_id.to_string(),
                generation: 1,
                home_identity,
                boot_id: "fixture-boot".into(),
            },
            workspace_id: Some(current.workspace_id.to_string()),
        },
    );
    let response = PrepareAgentResourcesResponse::new(
        lease.op_fence,
        PrepareAgentResourcesReceipt {
            rt_op_id: effect_key,
            resources: PreparedAgentResources {
                agent_id: slot,
                worktree_path: context.worktree.path.clone(),
                branch: context.worktree.branch.clone(),
                base_commit: context.worktree.base_commit.clone(),
                home: "/home/cma/agent".into(),
            },
            conversation_id,
            output_stream_id: uuid::Uuid::from_u128(1),
        },
    );
    let mutation = publication(&current, current.clone(), vec![], None, None);
    assert_eq!(
        mutation.validate_prepared_resources(&context, &current, &request, &response),
        Ok(())
    );
    for variant in [
        "runtime",
        "home",
        "fence",
        "origin",
        "worktree",
        "digest",
        "conversation",
        "stream",
    ] {
        let mut request = request.clone();
        let mut response = response.clone();
        match variant {
            "runtime" => request.provenance.as_mut().unwrap().runtime.generation += 1,
            "home" => request.provenance.as_mut().unwrap().runtime.home_identity = "foreign".into(),
            "fence" => response.authority_fence += 1,
            "origin" => request.provenance.as_mut().unwrap().originating_fence += 1,
            "worktree" => response
                .receipt
                .resources
                .worktree_path
                .push_str("-foreign"),
            "digest" => response.receipt.resources.base_commit = "b".repeat(40),
            "conversation" => response.receipt.conversation_id = ConversationId::new("foreign"),
            "stream" => response.receipt.output_stream_id = uuid::Uuid::nil(),
            _ => unreachable!(),
        }
        assert_eq!(
            mutation.validate_prepared_resources(&context, &current, &request, &response),
            Err(SandboxStoreError::Conflict),
            "{variant}",
        );
    }
}
