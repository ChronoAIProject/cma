//! Retained filesystem authority for deterministic runtime replacement tests.

#[doc(hidden)]
#[macro_export]
macro_rules! hosted_memory_home_binding {
    () => {

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;

use super::{provider_request_identity, InMemoryHostedBackend, MemoryRuntime, MutationLedger};
use cma_sandbox_adapter::memory_authority_policy::{memory_home_authority_allows, memory_home_identity};
use crate::provider::ProviderSandboxRequest;
use crate::{AdapterError, RuntimeHandle};

impl InMemoryHostedBackend {
    pub(super) async fn provision_runtime(
        &self,
        request: ProviderSandboxRequest,
    ) -> crate::Result<RuntimeHandle> {
        let identity = provider_request_identity(&request)?;
        let mut runtimes = self.runtimes.lock().await;
        if let Some((handle, runtime)) = runtimes.iter().find(|(_, runtime)| {
            provider_request_identity(&runtime.request).is_ok_and(|existing| {
                existing.sandbox_id == identity.sandbox_id
                    && existing.generation == identity.generation
            })
        }) {
            return if provider_request_identity(&runtime.request)? == identity {
                Ok(handle.clone())
            } else {
                Err(AdapterError::Rejected(
                    "sandbox identity belongs to another specification".into(),
                ))
            };
        }
        let id = self.next_handle.fetch_add(1, Ordering::Relaxed) + 1;
        let handle = RuntimeHandle(format!("runtime-{id}"));
        let mut runtime = MemoryRuntime {
            request,
            boot_id: format!("{id:032x}"),
            installation_ready: false,
            prepared_install: None,
            bootstrap_operation: None,
            credential_delivered: false,
            credential: None,
            workspaces: BTreeMap::new(),
            ledger: MutationLedger::default(),
            worktrees: BTreeMap::new(),
            worktree_bindings: BTreeMap::new(),
            homes: BTreeMap::new(),
            agents: BTreeMap::new(),
            restored_conversations: BTreeMap::new(),
            removed_workspaces: BTreeSet::new(),
            purged_slots: BTreeMap::new(),
        };
        let retained = self.retained_homes.lock().await;
        attach(&mut runtime, &runtimes, &retained)?;
        runtimes.insert(handle.clone(), runtime);
        Ok(handle)
    }
}

// formal: core — Select the actual nonempty Home environment value without changing its identity. | hosted::memory_authority_policy::memory_home_identity
fn identity(runtime: &MemoryRuntime) -> Option<&str> {
    memory_home_identity(runtime.request.env.get("CHRONO_RUNTIME_HOME_IDENTITY").map(String::as_str))
}

// formal: open — Join the actual optional Home, current owner observation and retained replacement before changing any custody. | hosted::memory_authority_policy::memory_home_retention
pub(super) fn retain(
    mut runtime: MemoryRuntime,
    homes: &mut BTreeMap<String, MemoryRuntime>,
) -> crate::Result<()> {
    let Some(home) = identity(&runtime).map(str::to_owned) else {
        return Ok(());
    };
    let owner = provider_request_identity(&runtime.request)?;
    if let Some(saved) = homes.get(&home) {
        let previous = provider_request_identity(&saved.request)?;
        if !memory_home_authority_allows(&previous.sandbox_id, &owner.sandbox_id, previous.generation, owner.generation) {
            return Err(AdapterError::Rejected(
                "retained home authority was superseded".into(),
            ));
        }
    }
    runtime.agents.clear();
    runtime.credential_delivered = false;
    runtime.credential = None;
    homes.insert(home, runtime);
    Ok(())
}

// formal: open — Join the actual Home presence, live occupancy, retained owner and successor generation before transferring custody. | hosted::memory_authority_policy::memory_home_attachment
pub(super) fn attach(
    runtime: &mut MemoryRuntime,
    live: &BTreeMap<RuntimeHandle, MemoryRuntime>,
    homes: &BTreeMap<String, MemoryRuntime>,
) -> crate::Result<()> {
    let Some(home) = identity(runtime) else {
        return Ok(());
    };
    if live.values().any(|other| identity(other) == Some(home)) {
        return Err(AdapterError::Rejected(
            "retained home is already mounted by a runtime".into(),
        ));
    }
    let Some(saved) = homes.get(home) else {
        return Ok(());
    };
    let previous = provider_request_identity(&saved.request)?;
    let next = provider_request_identity(&runtime.request)?;
    if !memory_home_authority_allows(&previous.sandbox_id, &next.sandbox_id, previous.generation, next.generation) {
        return Err(AdapterError::Rejected(
            "retained home belongs to another runtime authority".into(),
        ));
    }
    let request = runtime.request.clone();
    let boot_id = runtime.boot_id.clone();
    *runtime = saved.clone();
    runtime.request = request;
    runtime.boot_id = boot_id;
    Ok(())
}

#[cfg(test)]
mod retained_home_tests {
    use std::collections::BTreeMap;

    use super::super::{
        lifecycle_tests::{bootstrap_request, credential, envelope, fixture, open, open_request},
        state,
    };
    use crate::wire::v4::{
        InstallSkillPayload, PrepareAgentResourcesPayload, PurgeAgentSlotPayload,
        RestoreAndReopenBatchPayload, RetainedDirectoryTombstone, WorktreeTarget,
    };
    use crate::{AdapterError, ConversationId, SandboxAdapter};

    #[tokio::test]
    async fn v4_hosted_tombstones_require_the_retained_home_before_removing_a_directory() {
        let (adapter, backend, handle, receiver) = fixture().await;
        let bootstrap = adapter
            .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "fixture-bootstrap"))
            .await
            .unwrap();
        let workspace = bootstrap.receipt.default_workspace;
        let original = RetainedDirectoryTombstone {
            home_identity: receiver.home_identity.clone(),
            incarnation_id: workspace.workspace_id.clone(),
            path: workspace.path,
        };
        let foreign = RetainedDirectoryTombstone {
            home_identity: "foreign-home".into(),
            ..original.clone()
        };
        let request = |fence, key: &[u8], tombstones| {
            envelope(
                &receiver,
                None,
                fence,
                RestoreAndReopenBatchPayload {
                    rt_op_id: state::digest(key),
                    credential: credential(),
                    pending_dir_tombstones: tombstones,
                    agents: vec![],
                },
            )
        };
        let before = backend.snapshot(&handle).await.unwrap();
        assert!(matches!(
            adapter
                .restore_and_reopen_batch(
                    &handle,
                    &request(4, b"foreign-tombstone", vec![original.clone(), foreign]),
                )
                .await,
            Err(AdapterError::Rejected(message)) if message.contains("another retained home")
        ));
        assert_eq!(backend.snapshot(&handle).await.unwrap(), before);
        adapter
            .restore_and_reopen_batch(&handle, &request(5, b"valid-tombstone", vec![original]))
            .await
            .unwrap();
        assert!(backend
            .snapshot(&handle)
            .await
            .unwrap()
            .workspaces
            .is_empty());
    }

    #[tokio::test]
    async fn v4_hosted_worktree_tombstones_require_the_materialization_key() {
        let (adapter, backend, handle, receiver) = fixture().await;
        let bootstrap = adapter
            .bootstrap_runtime(
                &handle,
                &bootstrap_request(&receiver, "fixture-worktree-tombstone"),
            )
            .await
            .unwrap();
        let (opened, _) = open(&adapter, &handle, &receiver, "retired").await;
        backend
            .runtimes
            .lock()
            .await
            .get_mut(&handle)
            .unwrap()
            .agents
            .clear();
        let tree = RetainedDirectoryTombstone {
            home_identity: receiver.home_identity.clone(),
            incarnation_id: open_request(&receiver, "retired").request.rt_op_id,
            path: opened.cwd,
        };
        let workspace = RetainedDirectoryTombstone {
            home_identity: receiver.home_identity.clone(),
            incarnation_id: bootstrap.receipt.default_workspace.workspace_id,
            path: bootstrap.receipt.default_workspace.path,
        };
        let make_batch = |fence: u64, pending_dir_tombstones| {
            envelope(
                &receiver,
                None,
                fence,
                RestoreAndReopenBatchPayload {
                    rt_op_id: state::digest(&fence.to_be_bytes()),
                    credential: credential(),
                    pending_dir_tombstones,
                    agents: vec![],
                },
            )
        };
        let malformed = RetainedDirectoryTombstone {
            incarnation_id: "not-a-materialization-key".into(),
            ..tree.clone()
        };
        let before = backend.snapshot(&handle).await.unwrap();
        let batch = make_batch(4, vec![workspace, malformed.clone()]);
        assert!(
            matches!(adapter.restore_and_reopen_batch(&handle, &batch).await, Err(AdapterError::Rejected(message)) if message.contains("materialization key"))
        );
        assert_eq!(backend.snapshot(&handle).await.unwrap(), before);

        let stale = RetainedDirectoryTombstone {
            incarnation_id: state::digest(b"obsolete-worktree"),
            ..tree.clone()
        };
        adapter
            .restore_and_reopen_batch(&handle, &make_batch(5, vec![stale]))
            .await
            .unwrap();
        assert_eq!(backend.snapshot(&handle).await.unwrap(), before);
        adapter
            .restore_and_reopen_batch(&handle, &make_batch(6, vec![tree]))
            .await
            .unwrap();
        let after = backend.snapshot(&handle).await.unwrap();
        assert!(after.worktrees.is_empty());
        assert_eq!(after.homes, before.homes);
        assert_eq!(after.workspaces, before.workspaces);
        let purge = envelope(
            &receiver,
            Some("workspace-id"),
            2,
            PurgeAgentSlotPayload {
                rt_op_id: state::digest(b"fixture-purge-missing-worktree"),
                slot: opened.agent_id,
                worktree: Some(WorktreeTarget {
                    workspace: "main".into(),
                    name: "sibling".into(),
                }),
            },
        );
        assert!(matches!(
            adapter.purge_agent_slot(&handle, &purge).await,
            Err(AdapterError::OperationIdentityConflict(_))
        ));
        assert_eq!(backend.snapshot(&handle).await.unwrap(), after);
        adapter
            .restore_and_reopen_batch(&handle, &make_batch(7, vec![malformed]))
            .await
            .unwrap();
        assert_eq!(backend.snapshot(&handle).await.unwrap(), after);
    }

    #[tokio::test]
    async fn v4_hosted_prepared_adoption_keeps_the_seeded_conversation() {
        let (adapter, backend, handle, receiver) = fixture().await;
        adapter
            .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "fixture-prime"))
            .await
            .unwrap();
        let (seeded, resources) = open(&adapter, &handle, &receiver, "prepared").await;
        let seeded_stream =
            backend.runtimes.lock().await[&handle].agents[&seeded.agent_id].output_stream_id;
        let mut request = envelope(
            &receiver,
            Some("workspace-id"),
            4,
            PrepareAgentResourcesPayload {
                rt_op_id: state::digest(b"fixture-adopt-prep"),
                credential: credential(),
                resources,
                conversation_id: seeded.conversation_id.clone(),
                launch: seeded.launch,
            },
        );
        let adopted = adapter
            .prepare_agent_resources(&handle, &request)
            .await
            .unwrap();
        assert_eq!(adopted.receipt.conversation_id, seeded.conversation_id);
        assert_eq!(adopted.receipt.resources.worktree_path, seeded.cwd);
        assert_eq!(adopted.receipt.resources.home, seeded.home);
        assert!(!adopted.receipt.output_stream_id.is_nil());
        assert_eq!(adopted.receipt.output_stream_id, seeded_stream);
        request.authority_fence += 1;
        let replay = adapter
            .prepare_agent_resources(&handle, &request)
            .await
            .unwrap();
        assert_eq!(replay.receipt, adopted.receipt);
        assert_eq!(replay.authority_fence, request.authority_fence);

        request.authority_fence += 1;
        request.provenance.as_mut().unwrap().originating_fence = request.authority_fence;
        request.request.rt_op_id = state::digest(b"fixture-other-adoption");
        request.request.conversation_id = ConversationId::new("another-session");
        assert!(matches!(
            adapter.prepare_agent_resources(&handle, &request).await,
            Err(AdapterError::OperationIdentityConflict(_))
        ));
        request.request.conversation_id = seeded.conversation_id.clone();
        let mut previous_stream = seeded_stream;
        for key in ["home-change", "launch-change"] {
            request.authority_fence += 1;
            request.provenance.as_mut().unwrap().originating_fence = request.authority_fence;
            request.request.rt_op_id = state::digest(key.as_bytes());
            if key == "home-change" {
                request.request.resources.files.push(crate::HomeFile {
                    path: "fixture.txt".into(),
                    bytes: b"new".to_vec(),
                });
            } else {
                request.request.launch.args.push("fixture-arg".into());
            }
            let replacement = adapter
                .prepare_agent_resources(&handle, &request)
                .await
                .unwrap();
            assert_ne!(replacement.receipt.output_stream_id, previous_stream);
            let identity = crate::hosted::HostedAttachmentIdentity {
                runtime: handle.clone(),
                slot: seeded.agent_id.clone(),
                authority_fence: request.authority_fence,
                boot_id: receiver.boot_id.clone(),
                rt_op_id: request.request.rt_op_id.clone(),
                conversation_id: seeded.conversation_id.clone(),
                stream_id: Some(previous_stream),
            };
            let conversation = seeded.conversation_id.0.as_ref();
            let attach = crate::AgentOpenRequest::new(
                "fixture-reattach",
                crate::RuntimeOptions {
                    working_directory: seeded.cwd.clone(),
                    home_directory: seeded.home.clone(),
                    slot: seeded.agent_id.clone(),
                    ..Default::default()
                },
                Some(conversation.to_owned()),
            );
            let (updates, _receiver) = tokio::sync::mpsc::channel(1);
            let result = crate::hosted::with_hosted_attachment_identity(
                identity,
                adapter.reconnect_agent(
                    &handle,
                    request.authority_fence,
                    &attach,
                    attach.options.permission,
                    conversation,
                    updates,
                ),
            )
            .await;
            assert!(matches!(result, Err(AdapterError::Rejected(_))));
            previous_stream = replacement.receipt.output_stream_id;
        }
        assert_eq!(
            backend.snapshot(&handle).await.unwrap().agents,
            BTreeMap::from([(seeded.agent_id, seeded.conversation_id)])
        );
    }

    #[tokio::test]
    async fn profile_upgrade_uses_archive_identity_after_provider_drops_display_name() {
        fn skill(version: &str) -> crate::AgentSkill {
            crate::AgentSkill {
                id: "research".into(),
                name: Some("Research".into()),
                version: Some(version.into()),
                archive_sha256: "a".repeat(64),
                source_url: "https://skills.example/archive".into(),
            }
        }

        for mismatch in [None, Some("id"), Some("version"), Some("digest")] {
            let (adapter, backend, handle, receiver) = fixture().await;
            adapter
                .bootstrap_runtime(
                    &handle,
                    &bootstrap_request(&receiver, "fixture-skill-bootstrap"),
                )
                .await
                .unwrap();
            let (opened, _) = open(&adapter, &handle, &receiver, "skill-slot").await;
            let mut installed = skill("1.0");
            installed.name = None;
            let home = {
                let mut runtimes = backend.runtimes.lock().await;
                let home = runtimes
                    .get_mut(&handle)
                    .unwrap()
                    .homes
                    .get_mut(&opened.agent_id)
                    .unwrap();
                home.skills = vec![installed];
                home.clone()
            };
            let mut previous = skill("1.0");
            match mismatch {
                Some("id") => previous.id = "different".into(),
                Some("version") => previous.version = Some("9.0".into()),
                Some("digest") => previous.archive_sha256 = "c".repeat(64),
                None => {}
                _ => unreachable!(),
            }
            let install = crate::AgentSkillInstallRequest::upgrade(
                opened.agent_id.clone(),
                skill("1.1"),
                previous,
                None,
                1,
            );
            let mut request = envelope(
                &receiver,
                Some("workspace-id"),
                2,
                InstallSkillPayload {
                    rt_op_id: state::digest(b"fixture-upgrade"),
                    install,
                },
            );
            let original = request.clone();
            backend.record_install_skill_requests();
            backend.lose_next_lifecycle_response(&handle, &request.request.rt_op_id);
            let result = adapter.install_skill(&handle, &request).await;
            assert_eq!(
                backend.install_skill_requests(),
                [(handle.clone(), original.clone())]
            );
            if mismatch.is_some() {
                assert!(matches!(
                    result,
                    Err(AdapterError::OperationIdentityConflict(_))
                ));
                assert_eq!(
                    backend.snapshot(&handle).await.unwrap().homes[&opened.agent_id],
                    home
                );
            } else {
                assert!(matches!(result, Err(AdapterError::Unavailable(_))));
                assert_eq!(
                    backend.snapshot(&handle).await.unwrap().homes[&opened.agent_id].skills,
                    vec![skill("1.1")]
                );
                request.authority_fence = 3;
                let replay = adapter.install_skill(&handle, &request).await.unwrap();
                assert_eq!(replay.authority_fence, 3);
                assert_eq!(replay.receipt.rt_op_id, original.request.rt_op_id);
                assert_eq!(
                    replay.receipt.installed,
                    crate::AgentSkillInstallReceipt::from_request(&original.request.install)
                );
                assert_eq!(
                    backend.install_skill_requests(),
                    [(handle.clone(), original), (handle.clone(), request)],
                );
                assert_eq!(
                    backend.snapshot(&handle).await.unwrap().homes[&opened.agent_id].skills,
                    vec![skill("1.1")]
                );
            }
        }
    }
}
    };
}
