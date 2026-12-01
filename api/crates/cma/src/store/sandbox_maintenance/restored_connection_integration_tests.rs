use super::*;
use crate::store::agent_ownership::command_test_support::handoff;
use layer2_core::profiles::{SkillRef, SkillSource};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentConnectionRecoveryCandidate, WorktreeStore};
use layer2_core::sandbox::{AgentSkillInstallation, Worktree, WorktreeStatus};
use mongodb::bson::Bson;

fn restored_rotation(sandbox: &mut Sandbox, publish: bool) {
    let admitted_ms =
        i64::try_from(layer2_core::seconds_from_rfc3339(IDLE_AT).unwrap()).unwrap() * 1_000;
    sandbox.hydrate_operation_lease(ActiveOpLease::successor(
        None,
        format!("restore-{}", sandbox.id),
        MajorOpKind::UpdateSandboxImage,
        "restore-member".into(),
        admitted_ms,
    ));
    sandbox.status = if publish {
        SandboxStatus::Active
    } else {
        SandboxStatus::Rotating
    };
    let runtime = sandbox.runtime.as_mut().unwrap();
    runtime.runtime_version = "image-v2".into();
    runtime.boot_id = Some("a".repeat(32));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn runtime_update_mongo_claims_only_proven_restored_connections() {
    for publish in [false, true] {
        for scenario in [
            "connection",
            "skill",
            "generation",
            "conversation",
            "member",
            "phase",
            "dispatch",
            "cleanup",
            "credential",
            "stopped",
        ] {
            let (client, name, store) = database().await;
            let mut sandbox = active_sandbox(&format!("sbx_restore_{publish}_{scenario}"));
            restored_rotation(&mut sandbox, publish);
            let mut agent = ready_agent(&sandbox, &format!("agt_restore_{publish}_{scenario}"));
            let conversation = agent.conversation.conversation_id.clone().unwrap();
            agent.hydrate_operation_fence(1);
            match scenario {
                "skill" => agent
                    .work
                    .live_skills
                    .push(AgentSkillInstallation::new(SkillRef {
                        source: SkillSource::Ornn,
                        id: layer2_core::SkillId("recovery-skill".into()),
                        version: Some("1".into()),
                    })),
                "generation" => agent.conversation.runtime_generation = Some(2),
                "conversation" => agent.conversation.conversation_id = Some("foreign".into()),
                "phase" => {
                    let mut lease = sandbox.operation_lease().unwrap().clone();
                    lease.phase = OpExecPhase::FencingRollback;
                    sandbox.hydrate_operation_lease(Some(lease));
                }
                "dispatch" => agent.status = AgentStatus::Starting,
                "cleanup" => agent.status = AgentStatus::Deleting,
                "credential" => {
                    sandbox.credential.delivered = false;
                    sandbox.credential.pending = sandbox.credential.current.take();
                }
                "stopped" => {
                    agent.status = AgentStatus::Stopped;
                    agent.stopped_at = Some(IDLE_AT.into());
                    agent.stop_reason = Some(layer2_core::sandbox::AgentStopReason::Owner);
                }
                _ => {}
            }
            store.create_sandbox(sandbox.clone()).await.unwrap();
            store.sandboxes.update_one(doc! {"_id": sandbox.id.as_str()}, doc! {"$set": {
                "op_lease": crate::store::sandbox_mongo::record_bson(sandbox.operation_lease().unwrap()).unwrap(),
            }}).await.unwrap();
            let workspace = super::runtime_update_integration_tests::workspace(&sandbox);
            store.create_workspace(workspace.clone()).await.unwrap();
            let tree = Worktree {
                id: agent.worktree_id.clone(),
                workspace_id: workspace.id.clone(),
                sandbox_id: sandbox.id.clone(),
                owner: agent.owner.clone(),
                name: "wt-1".into(),
                path: format!("{}/.worktrees/wt-1", workspace.path),
                branch: "cma/wt-1".into(),
                base_commit: workspace.resolved_commit.clone().unwrap(),
                status: WorktreeStatus::Ready,
                agent_id: Some(agent.id.clone()),
                revision: 1,
            };
            store.create_worktree(tree).await.unwrap();
            insert_agent(&store, &agent, IDLE_AT).await;
            if scenario != "member" {
                let runtime = sandbox.runtime.as_ref().unwrap();
                store.agents.update_one(doc! {"_id":agent.id.as_str()}, doc! {"$set": {"runtime_attachment": {
                    "version":1_i64, "runtime_id":&runtime.runtime_id, "provision_generation":1_i64, "boot_id":runtime.boot_id.as_ref().unwrap(),
                    "rt_op_id":"b".repeat(64), "authority_fence":1_i64, "conversation_id":&conversation, "conversation_generation":1_i64, "stream_id": Bson::Null,
                }}}).await.unwrap();
            }
            let managers = handoff(&store, &agent.id).await;
            let before = managers.store.get_agent(&agent.id).await.unwrap().unwrap();
            let parent_ready = sandbox.restored_connection_is_ready(&agent);
            let candidate_eligible = AgentConnectionRecoveryCandidate::from_agent(&before)
                .is_some_and(|candidate| candidate.recovery_eligible);
            let witness = managers
                .store
                .read_runtime_attachment(&managers.current.token, None)
                .await
                .unwrap();
            let expected = publish && matches!(scenario, "connection" | "skill");
            assert_eq!(
                parent_ready && candidate_eligible && witness.is_some(),
                expected,
                "{publish} {scenario}"
            );
            if let Some(witness) = witness.filter(|_| expected) {
                assert_eq!(witness.agent, before);
                assert_eq!(witness.attachment.conversation_id, conversation);
                assert_eq!(witness.attachment.conversation_generation, 1);
                assert_eq!(witness.attachment.authority_fence, 1);
            }
            assert!(managers
                .store
                .read_runtime_attachment(&managers.past.token, None)
                .await
                .unwrap()
                .is_none());
            assert_eq!(
                managers.store.get_agent(&agent.id).await.unwrap(),
                Some(before)
            );
            assert_eq!(
                managers
                    .store
                    .get_sandbox(&sandbox.id)
                    .await
                    .unwrap()
                    .unwrap()
                    .revision,
                sandbox.revision
            );
            let parent_row = managers
                .store
                .sandboxes
                .find_one(doc! {"_id": sandbox.id.as_str()})
                .await
                .unwrap()
                .unwrap();
            assert!(!parent_row.contains_key("runtime_writer_claim_fence"));
            client.database(&name).drop().await.unwrap();
        }
    }
}
