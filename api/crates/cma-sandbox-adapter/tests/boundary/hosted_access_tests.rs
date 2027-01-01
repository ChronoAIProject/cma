use cma_sandbox_adapter::hosted_access::*;

#[test]
fn runtime_scope_boundaries() {
    let yes = runtime_scope(("s", 1), ("s", 1));
    let drift = runtime_scope(("s", 1), ("s", 2));
    let outside = runtime_scope(("s", 1), ("t", 1));
    assert!(yes && !drift && !outside);
}

#[test]
fn readiness_boundaries() {
    let yes = readiness(true, "a", "a", true, false);
    let drift = readiness(true, "a", "b", true, false);
    let outside = readiness(false, "a", "a", true, false);
    assert_eq!(yes, Readiness::Ready);
    assert_eq!(drift, Readiness::Stale);
    assert_eq!(outside, Readiness::Unsupported);
}

#[test]
fn read_budget_boundaries() {
    let yes = read_budget(1, 1);
    let drift = read_budget(0, 1);
    let outside = read_budget(2, 1);
    assert!(yes && !drift && !outside);
}

#[test]
fn file_target_boundaries() {
    let yes = file_target("a");
    let drift = file_target("");
    let outside = file_target("/");
    assert!(yes && !drift && outside);
}

#[test]
fn write_digest_boundaries() {
    let yes = write_digest(Some(
        "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
    ));
    let drift = write_digest(Some(
        "gggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggg",
    ));
    let outside = write_digest(Some("a"));
    assert!(yes && !drift && !outside);
}

#[test]
fn workspace_lineage_boundaries() {
    let yes = workspace_lineage("repo", "repo");
    let drift = workspace_lineage("repo", "other");
    let outside = workspace_lineage("a", "A");
    assert!(yes && !drift && !outside);
}

#[test]
fn purge_slot_boundaries() {
    let yes = purge_slot("slot", "slot");
    let drift = purge_slot("first", "last");
    let outside = purge_slot("one", "ONE");
    assert!(yes && !drift && !outside);
}

#[test]
fn stopped_slot_boundaries() {
    let yes = stopped_slot("slot", "slot", 0);
    let drift = stopped_slot("slot", "slot", 1);
    let outside = stopped_slot("a", "b", 0);
    assert!(yes && !drift && !outside);
}

#[test]
fn restart_lineage_boundaries() {
    let yes = restart_lineage(("s", "a"), ("s", "a"));
    let drift = restart_lineage(("s", "a"), ("s", "b"));
    let outside = restart_lineage(("s", "a"), ("t", "a"));
    assert!(yes && !drift && !outside);
}

#[test]
fn context_recovery_boundaries() {
    let yes = context_recovery(Some(1), false);
    let drift = context_recovery(Some(0), false);
    let outside = context_recovery(Some(1), true);
    assert!(yes && !drift && !outside);
}

#[test]
fn attachment_scope_boundaries() {
    let yes = attachment_scope("c", None, 1);
    let drift = attachment_scope("c", Some("d"), 1);
    let outside = attachment_scope("c", None, 0);
    assert!(yes && !drift && !outside);
}

#[test]
fn attachment_receipt_boundaries() {
    let yes = attachment_receipt("s", Some("s"));
    let drift = attachment_receipt("s", Some("t"));
    let outside = attachment_receipt("s", None);
    assert!(yes && !drift && !outside);
}

#[test]
fn conversation_size_boundaries() {
    let yes = conversation_size(512);
    let drift = conversation_size(513);
    let outside = conversation_size(0);
    assert!(yes && !drift && !outside);
}

#[test]
fn retained_successor_boundaries() {
    let yes = retained_successor("s", "s", 1, 2, true, true, true);
    let drift = retained_successor("s", "s", 1, 2, true, true, false);
    let outside = retained_successor("s", "s", 1, 1, true, true, true);
    assert!(yes && !drift && !outside);
}

#[test]
fn cache_attachment_boundaries() {
    use CacheAttachment::*;
    for (adopting, new_owner) in [(false, Refuse), (true, Insert)] {
        assert_eq!(cache_attachment(None, adopting), Insert);
        assert_eq!(cache_attachment(Some((true, false)), adopting), Keep);
        assert_eq!(cache_attachment(Some((true, true)), adopting), Keep);
        assert_eq!(cache_attachment(Some((false, false)), adopting), Refuse);
        assert_eq!(cache_attachment(Some((false, true)), adopting), new_owner);
    }
}

#[test]
fn transition_identity_boundaries() {
    let yes = transition_identity("h", "h", 2, 2, true, "c", "v");
    let drift = transition_identity("h", "h", 2, 2, false, "c", "v");
    let outside = transition_identity("h", "h", 2, 2, true, "", "v");
    assert!(yes && !drift && !outside);
}

#[test]
fn transition_successor_boundaries() {
    let yes = transition_successor(1, 2, true);
    let drift = transition_successor(2, 2, true);
    let outside = transition_successor(1, 2, false);
    assert!(yes && !drift && !outside);
}

#[test]
fn finality_scope_boundaries() {
    let yes = finality_scope(true, "op", "op");
    let drift = finality_scope(false, "op", "op");
    let outside = finality_scope(true, "op", "old");
    assert!(yes && !drift && !outside);
}

#[test]
fn retirement_target_boundaries() {
    let yes = retirement_target("a", "a");
    let drift = retirement_target("a", "b");
    let outside = retirement_target("b", "a");
    assert!(yes && !drift && !outside);
}

#[test]
fn suspend_evidence_boundaries() {
    let yes = suspend_evidence("r", "r", "1", "1", Some("a"), "a");
    let drift = suspend_evidence("r", "r", "1", "1", None, "a");
    let outside = suspend_evidence("r", "r", "1", "2", Some("a"), "a");
    assert!(yes && !drift && !outside);
}

#[test]
fn retained_image_boundaries() {
    let yes = retained_image(4, "img", 4, Some("img"));
    let drift = retained_image(4, "img", 4, None);
    let outside = retained_image(4, "img", 5, Some("img"));
    assert!(yes && !drift && !outside);
}

#[test]
fn archive_echo_boundaries() {
    let yes = archive_echo("a", "a");
    let drift = archive_echo("a", "b");
    let outside = archive_echo("b", "a");
    assert!(yes && !drift && !outside);
}

use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_adapter::hosted_adapter::Refusal;
use cma_sandbox_adapter::hosted_finality::{finalize, retire};
use cma_sandbox_contract::runtime::{
    RuntimeLifecycle, RuntimeObservation, RuntimeTransitionAction, RuntimeTransitionPermit,
};

#[tokio::test]
async fn invalid_receipt_retains_state() {
    for (valid, original, operation) in [
        (false, true, "remove"),
        (true, false, "remove"),
        (true, true, "another"),
        (true, true, "remove"),
    ] {
        let mut released = false;
        let result = finalize(
            "remove",
            async { Ok::<_, Refusal>(operation) },
            |_| {
                if valid {
                    Ok(())
                } else {
                    Err(Refusal::Rejected("malformed"))
                }
            },
            |_| original,
            |op| *op,
            async {
                released = true;
            },
        )
        .await;
        assert_eq!(released, valid && original && operation == "remove");
        assert_eq!(result.is_ok(), released);
    }
}

#[tokio::test]
async fn failed_retirement_retains_state() {
    let mut released = false;
    let response = retire(async { Err(Refusal::Unavailable("timeout")) }, async {
        released = true;
    })
    .await;
    assert_eq!(response, Err(Refusal::Unavailable("timeout")));
    assert!(!released);
    retire(async { Ok::<_, Refusal>(()) }, async {
        released = true;
    })
    .await
    .unwrap();
    assert!(released);
}

#[test]
fn permit_rejects_drift() {
    use cma_sandbox_adapter::hosted_transition::matches_permit;
    use RuntimeTransitionAction::{Resume, Suspend};
    let handle = RuntimeHandle("one".into());
    let permit = RuntimeTransitionPermit {
        runtime: handle.clone(),
        generation: 2,
        controller_uid: "c".into(),
        resource_version: "3".into(),
        operation_id: "1".repeat(64),
        action: Suspend,
    };
    assert!(matches_permit(&handle, 2, &permit, Some(Suspend)));
    assert!(matches_permit(&handle, 2, &permit, None));
    assert!(!matches_permit(&handle, 2, &permit, Some(Resume)));
    assert!(!matches_permit(&handle, 1, &permit, None));
    assert!(!matches_permit(
        &RuntimeHandle("two".into()),
        2,
        &permit,
        None
    ));
    assert!(cma_sandbox_adapter::hosted_suspension::admitted(
        &handle,
        "3",
        Some("c"),
        &permit
    ));
    assert!(!cma_sandbox_adapter::hosted_suspension::admitted(
        &handle,
        "3",
        Some("other"),
        &permit
    ));
    assert!(!cma_sandbox_adapter::hosted_suspension::admitted(
        &handle, "3", None, &permit
    ));
}

#[test]
fn ambiguous_inventory_is_refused() {
    use cma_sandbox_adapter::hosted_inventory::valid_inventory;
    let item = RuntimeObservation {
        sandbox_id: "sandbox".into(),
        generation: 1,
        handle: RuntimeHandle("runtime".into()),
        image_sha256: "a".repeat(43),
        spec_fingerprint: "b".repeat(43),
        runtime_contract: "v4".into(),
        lifecycle: RuntimeLifecycle {
            state: "Ready".into(),
            reason: None,
        },
    };
    assert!(valid_inventory(std::slice::from_ref(&item)));
    let mut next = item.clone();
    next.generation += 1;
    assert!(!valid_inventory(&[item.clone(), next.clone()]));
    next.handle.0.push('2');
    assert!(valid_inventory(&[item.clone(), next.clone()]));
    next.generation = item.generation;
    assert!(!valid_inventory(&[item, next]));
}

#[test]
fn archive_cannot_change_digest() {
    use cma_runtime_wire::wire::ResponseFrame;
    use cma_sandbox_adapter::hosted_sandbox_methods::archive_receipt;
    let frame = || ResponseFrame::CacheSkillArchive {
        sha256: "a".repeat(64),
    };
    assert!(archive_receipt(&"a".repeat(64), frame()).is_ok());
    assert!(archive_receipt(&"b".repeat(64), frame()).is_err());
}

use cma_runtime_wire::wire::v4::*;
use cma_runtime_wire::AgentSlot;
use cma_sandbox_adapter::{hosted_agent_methods, hosted_workspace};

#[tokio::test]
async fn purge_requires_current_authority_and_matching_receipt() {
    let request = PurgeAgentSlotRequest {
        authority_fence: 7,
        request: PurgeAgentSlotPayload {
            rt_op_id: "one".into(),
            slot: AgentSlot::new("a"),
            worktree: None,
        },
        provenance: None,
        startup_access_tool: None,
    };
    let refused = Refusal::Rejected("target");
    let result = hosted_agent_methods::purge(&request, async { Err(refused) }, async || {
        panic!("provider ran before target admission")
    })
    .await;
    assert_eq!(result, Err(refused));
    for (fence, id, slot, accepted) in [
        (7, "one", "a", true),
        (6, "one", "a", false),
        (7, "old", "a", false),
        (7, "one", "b", false),
    ] {
        let response = PurgeAgentSlotResponse {
            authority_fence: fence,
            receipt: PurgeAgentSlotReceipt {
                rt_op_id: id.into(),
                slot: AgentSlot::new(slot),
            },
            runtime_status: None,
        };
        let actual =
            hosted_agent_methods::purge(&request, async { Ok::<_, Refusal>(()) }, async || {
                Ok(response.clone())
            })
            .await;
        assert_eq!(actual.is_ok(), accepted);
    }
}

#[tokio::test]
async fn workspace_removal_checks_the_admitted_parent_and_receipt() {
    let request = RemoveWorkspaceRequest {
        authority_fence: 9,
        request: RemoveWorkspacePayload {
            rt_op_id: "remove".into(),
            workspace_id: "one".into(),
            name: "main".into(),
            agent_slots: vec![],
        },
        provenance: None,
        startup_access_tool: None,
    };
    let refused = Refusal::Rejected("target");
    let result = hosted_workspace::remove(&request, async { Err(refused) }, async || {
        panic!("removal before admission")
    })
    .await;
    assert_eq!(result, Err(refused));
    for (fence, id, workspace, accepted) in [
        (9, "remove", "one", true),
        (8, "remove", "one", false),
        (9, "old", "one", false),
        (9, "remove", "two", false),
    ] {
        let response = RemoveWorkspaceResponse {
            authority_fence: fence,
            receipt: RemoveWorkspaceReceipt {
                rt_op_id: id.into(),
                workspace_id: workspace.into(),
            },
            runtime_status: None,
        };
        let result =
            hosted_workspace::remove(&request, async { Ok::<_, Refusal>(()) }, async || {
                Ok(response.clone())
            })
            .await;
        assert_eq!(result.is_ok(), accepted);
    }
}

mod file_dispatch {
    use super::Refusal;
    use cma_runtime_wire::{
        agent_filesystem::{
            AgentFileDeleteReceipt, AgentFileDeleteRequest, AgentFileReadReceipt,
            AgentFileReadRequest,
        },
        home_volume::{HomeVolumeMode, HomeVolumePolicy},
        runtime_failure::WireValueError,
        runtime_status::RuntimeStatus,
        wire::{RequestFrame, ResponseFrame},
    };
    use cma_sandbox_adapter::hosted_files::{delete_file, Access, FileState};
    use std::sync::Mutex;

    #[derive(Debug)]
    struct Denied;
    impl From<Refusal> for Denied {
        fn from(_: Refusal) -> Self {
            Self
        }
    }
    impl From<WireValueError> for Denied {
        fn from(_: WireValueError) -> Self {
            Self
        }
    }

    struct Binding(HomeVolumePolicy);
    impl FileState for Binding {
        type Home = HomeVolumePolicy;
        fn identity(&self) -> (&str, u64) {
            ("s", 1)
        }
        fn home(&self) -> Option<&Self::Home> {
            Some(&self.0)
        }
        fn policy(home: &Self::Home) -> &HomeVolumePolicy {
            home
        }
    }
    struct Runtime {
        events: Mutex<Vec<&'static str>>,
        full: bool,
        pending: bool,
    }
    impl Access for Runtime {
        type State = Binding;
        type Error = Denied;
        async fn known(&self) -> Result<Binding, Denied> {
            self.events.lock().unwrap().push("known");
            Ok(Binding(HomeVolumePolicy {
                mode: if self.full {
                    HomeVolumeMode::NativeVctFullHomeV2
                } else {
                    HomeVolumeMode::default()
                },
                storage_class: "fast".into(),
                capacity_gib: 1,
                template_name: String::new(),
                template_generation: String::new(),
            }))
        }
        async fn status(&self) -> Result<RuntimeStatus, Denied> {
            self.events.lock().unwrap().push("status");
            Ok(RuntimeStatus {
                agent_filesystem: true,
                boot_id: "a".repeat(32),
                sandbox_id: "s".into(),
                generation: 1,
                home_identity: "h".repeat(64),
                installation_ready: true,
                credential_ready: true,
                restore_pending: self.pending,
                agent_processes: 0,
                owner_watermark: None,
                agent_browser: false,
                agent_attachment_upload: false,
                agent_skill_install: false,
                agent_skill_upgrade: false,
                agent_model_catalog: false,
                exact_github_credential_route: false,
                github_repository_scope: false,
            })
        }
        async fn exchange(&self, frame: RequestFrame) -> Result<ResponseFrame, Denied> {
            let RequestFrame::DeleteAgentFile(delete) = frame else {
                panic!("unrelated operation")
            };
            assert!(delete.recursive);
            assert!(!delete.owner_access);
            assert_eq!(delete.protected_paths, [".control"]);
            self.events.lock().unwrap().push("delete");
            Ok(ResponseFrame::DeleteAgentFile(AgentFileDeleteReceipt {
                path: delete.path,
                deleted: true,
            }))
        }
        async fn read_bound(
            &self,
            _: &HomeVolumePolicy,
            _: &AgentFileReadRequest,
        ) -> Result<Option<AgentFileReadReceipt>, Denied> {
            panic!("read during deletion")
        }
        async fn read_status(&self) -> Result<RuntimeStatus, Denied> {
            panic!("read during deletion")
        }
        async fn read_exchange(&self, _: RequestFrame) -> Result<ResponseFrame, Denied> {
            panic!("read during deletion")
        }
        async fn check_content(&self, _: &AgentFileReadReceipt) -> Result<(), Denied> {
            panic!("read during deletion")
        }
    }

    #[tokio::test]
    async fn generation_and_boot_precede_delete() {
        for (path, full, generation, boot, pending, trace) in [
            ("", true, 1, "a", false, &[][..]),
            ("../other", true, 1, "a", false, &[]),
            ("docs/a", false, 1, "a", false, &["known"]),
            ("docs/a", true, 2, "a", false, &["known", "status"]),
            ("docs/a", true, 1, "b", false, &["known", "status"]),
            ("docs/a", true, 1, "a", true, &["known", "status"]),
            (
                "docs/a",
                true,
                1,
                "a",
                false,
                &["known", "status", "delete"],
            ),
        ] {
            let runtime = Runtime {
                events: Mutex::new(Vec::new()),
                full,
                pending,
            };
            let request = AgentFileDeleteRequest {
                owner_access: false,
                protected_paths: vec![".control".into()],
                sandbox_id: "s".into(),
                runtime_generation: generation,
                boot_id: boot.repeat(32),
                path: path.into(),
                recursive: true,
            };
            let outcome = delete_file(&runtime, &request).await;
            assert_eq!(*runtime.events.lock().unwrap(), trace);
            if trace.last() == Some(&"delete") {
                assert_eq!(
                    outcome.unwrap(),
                    AgentFileDeleteReceipt {
                        path: path.into(),
                        deleted: true
                    }
                );
            } else {
                assert!(outcome.is_err());
            }
        }
    }
}

#[test]
fn retirement_home_requires_original_value() {
    assert_eq!(retirement_home(Some("original-home")), Ok("original-home"));
    assert_eq!(
        retirement_home::<&str>(None),
        Err("retirement requires the original home")
    );
}
