use std::collections::HashSet;
use std::path::{Path, PathBuf};

use layer3_adapter::wire::v4::{
    AgentFault, AgentReopenOutcome, ReopenAgent, Reopened, RestoreAndReopenBatchPayload,
    RestoreAndReopenBatchReceipt, RetainedDirectoryTombstone,
};

use super::Supervisor;
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit};
use crate::paths::{safe_component, safe_relative};
use crate::workspace_removal_paths::{inspect_live, Presence};
use crate::workspace_source::trash::{atomic_move_to_trash, OwnedPath};

impl Supervisor {
    pub(crate) async fn restore_and_reopen_batch_effect(
        &self,
        permit: &MutationPermit,
        _started: bool,
        request: RestoreAndReopenBatchPayload,
    ) -> Fenced<RestoreAndReopenBatchReceipt> {
        let binding = self.require_bootstrap_binding()?;
        let installation = crate::install_state::inspect(&self.config)?;
        if !binding.installation_ready(installation.as_ref())? {
            return Err(RuntimeError::rejected(
                "retained_installation_unconfirmed",
                "retained reopen requires the original completed installation",
            ));
        }
        let RestoreAndReopenBatchPayload {
            rt_op_id,
            credential,
            pending_dir_tombstones,
            agents,
        } = request;
        validate_agents(&self.config, &agents)?;
        let frame = self
            .validate_bootstrap_credential(&rt_op_id, credential)
            .await?;
        let mut prior_faults = match self.clear_prior_batch_slot_writers(permit, &agents).await? {
            Ok(faults) => faults,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let live = self.agents.read().await;
        let protected_paths = agents
            .iter()
            .flat_map(|agent| [&agent.cwd, &agent.home])
            .chain(
                live.values()
                    .flat_map(|process| [&process.launch.cwd, &process.launch.home]),
            )
            .map(PathBuf::from)
            .collect::<Vec<_>>();
        drop(live);
        let config = self.config.clone();
        let operation = rt_op_id.clone();
        let ledger = self.mutations.mutation_ledger()?;
        if let Err(refusal) = ledger
            .publish_mutation(permit, move || {
                apply_tombstones(
                    &config,
                    &operation,
                    &pending_dir_tombstones,
                    &protected_paths,
                )
            })
            .await?
        {
            return Ok(Err(refusal));
        }
        self.activate_bootstrap_credential(&frame).await?;

        let outcomes = futures_util::future::join_all(agents.into_iter().map(|agent| {
            let fault = prior_faults.remove(&agent.agent_id);
            self.reopen_batch_slot(permit, &rt_op_id, agent, fault)
        }))
        .await;
        let mut agents = Vec::with_capacity(outcomes.len());
        // All in-flight slots settle before deciding the batch outcome, so a
        // retry can recover exact per-slot evidence in the same order.
        for outcome in outcomes {
            match outcome? {
                Ok(Ok(reopened)) => agents.push(AgentReopenOutcome::Reopened(reopened)),
                Ok(Err(fault)) => agents.push(AgentReopenOutcome::AgentFault(fault)),
                Err(refusal) => return Ok(Err(refusal)),
            }
        }
        Ok(Ok(RestoreAndReopenBatchReceipt { rt_op_id, agents }))
    }

    async fn reopen_batch_slot(
        &self,
        permit: &MutationPermit,
        operation: &str,
        agent: ReopenAgent,
        prior_fault: Option<RuntimeError>,
    ) -> Fenced<std::result::Result<Reopened, AgentFault>> {
        let agent_id = agent.agent_id.clone();
        let conversation_id = agent.conversation_id.clone();
        let prior_failed = prior_fault.is_some();
        let result = match prior_fault {
            Some(error) => Err(error),
            None => self.reopen_slot(permit, operation, agent).await,
        };
        match result {
            Ok(Ok(reopened))
                if reopened.agent_id == agent_id && reopened.conversation_id == conversation_id =>
            {
                Ok(Ok(Ok(reopened)))
            }
            Ok(Ok(_)) => Err(RuntimeError::unavailable(
                "retained_reopen_receipt_mismatch",
                "reopened slot did not prove the original conversation",
            )),
            Ok(Err(refusal)) => Ok(Err(refusal)),
            // The slot owner returns a terminal failure only after proving
            // the failed attempt left no process. For an uncertain cleanup
            // the parent operation must remain recoverable.
            Err(error) if prior_failed || !error.retryable => {
                tracing::warn!(
                    operation,
                    slot = agent_id.as_str(),
                    code = error.code,
                    "retained slot did not reopen"
                );
                Ok(Ok(Err(AgentFault {
                    agent_id,
                    code: error.code,
                    detail: "the retained conversation could not be reopened".into(),
                })))
            }
            Err(error) => Err(error),
        }
    }
}

fn validate_agents(config: &RuntimeConfig, agents: &[ReopenAgent]) -> Result<()> {
    let mut slots = HashSet::new();
    if agents.len() > super::MAX_AGENT_SLOTS {
        return Err(invalid_batch(
            "retained batch exceeds the runtime slot limit",
        ));
    }
    for agent in agents {
        let slot = agent.agent_id.as_str();
        safe_component(slot, "retained agent slot")?;
        if !slots.insert(slot)
            || agent.conversation_id.0.is_empty()
            || Path::new(&agent.home) != config.agent_home(slot)
            || crate::worktree::parse_path(&config.home, Path::new(&agent.cwd)).is_none()
        {
            return Err(invalid_batch(
                "invalid or duplicated retained agent identity",
            ));
        }
    }
    Ok(())
}

fn apply_tombstones(
    config: &RuntimeConfig,
    operation: &str,
    tombstones: &[RetainedDirectoryTombstone],
    protected_paths: &[PathBuf],
) -> Result<()> {
    crate::persistent_home::verify(config)?;
    let mut owned = Vec::with_capacity(tombstones.len());
    let mut selected = HashSet::new();
    for tombstone in tombstones {
        if Some(tombstone.home_identity.as_str()) != config.home_identity.as_deref() {
            return Err(invalid_batch("tombstone names another retained home"));
        }
        safe_component(&tombstone.incarnation_id, "directory incarnation")?;
        let path = Path::new(&tombstone.path);
        let relative = path
            .strip_prefix(&config.home)
            .ok()
            .and_then(Path::to_str)
            .ok_or_else(|| invalid_batch("tombstone is outside the retained home"))?;
        let relative = safe_relative(relative, "retained directory tombstone")?;
        let components = relative
            .iter()
            .map(|component| component.to_str().expect("validated UTF-8"))
            .collect::<Vec<_>>();
        let present = directory_present(&config.home, &relative)?;
        let original = match components.as_slice() {
            [workspace] if !workspace.starts_with('.') => {
                present
                    && inspect_live(&config.home, &tombstone.incarnation_id, workspace)?
                        == Presence::Original
            }
            [".cma", "agents", slot, "home"] if *slot == tombstone.incarnation_id => present,
            [workspace, ".worktrees", name] => {
                safe_component(workspace, "workspace")?;
                safe_component(name, "worktree")?;
                present
                    && crate::worktree::matches_retained_incarnation(
                        &config.home,
                        workspace,
                        name,
                        &tombstone.incarnation_id,
                    )?
            }
            _ => return Err(invalid_batch("tombstone is not a managed directory")),
        };
        if original {
            if protected_paths
                .iter()
                .any(|protected| protected.starts_with(path))
            {
                return Err(invalid_batch("tombstone overlaps a retained or live slot"));
            }
            if selected.insert(path) {
                owned.push((path, OwnedPath::capture(&config.home, path)?));
            }
        }
    }
    // Child entries must move while their validated parent paths still exist.
    owned.sort_by_key(|(path, _)| std::cmp::Reverse(path.components().count()));
    for (_, target) in owned {
        atomic_move_to_trash(&config.home, &target, operation)?;
    }
    if !tombstones.is_empty() && directory_present(&config.home, Path::new(".trash"))? {
        crate::fs_durability::sync_directory(&config.home.join(".trash")).map_err(tombstone_io)?;
    }
    tracing::info!(
        operation,
        tombstones = tombstones.len(),
        "retained directory tombstones settled"
    );
    Ok(())
}

fn directory_present(root: &Path, relative: &Path) -> Result<bool> {
    let mut path = root.to_path_buf();
    for component in relative {
        path.push(component);
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => return Err(invalid_batch("tombstone traverses a non-directory")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // A previous attempt may have lost its reply after rename.
                crate::fs_durability::sync_parent(&path).map_err(tombstone_io)?;
                return Ok(false);
            }
            Err(error) => return Err(tombstone_io(error)),
        }
    }
    Ok(true)
}

fn tombstone_io(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable(
        "retained_tombstone_unavailable",
        format!("retained directory I/O: {error}"),
    )
}

fn invalid_batch(detail: &'static str) -> RuntimeError {
    RuntimeError::rejected("retained_batch_invalid", detail)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use layer3_adapter::runtime_bootstrap::validate_reopen_batch_receipt;
    use layer3_adapter::wire::{v4::*, FencedRequest};
    use layer3_adapter::AgentSlot;

    use super::*;
    use crate::supervisor::restore_tests::{bootstrap, credential, receipt, Fixture};

    const AGENT: &str = r#"
while IFS= read -r request; do
    id=$(printf '%s\n' "$request" | sed -nE 's/.*"id":[[:space:]]*("[^"]*"|[0-9]+).*/\1/p')
    case "$request" in
        *session/new*)
            mkdir -p "$HOME/sessions" || exit 16
            printf '{"payload":{"id":"%s"}}\n' "$1" > "$HOME/sessions/retained.jsonl" || exit 17
            result=$(printf '{"sessionId":"%s"}' "$1") ;;
        *session/load*)
            if [ -d "$2/deleted-project" ]; then exit 13; fi
            case "$request" in *"\"sessionId\":\"$1\""*) ;; *) exit 14 ;; esac
            printf 'load\n' >> "$3/$1"
            if [ "$1" = bad ]; then
                printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32603,"message":"unreadable fixture"}}\n' "$id"
                continue
            fi
            attempts=0
            until [ -s "$3/left" ] && [ -s "$3/right" ]; do
                attempts=$((attempts + 1))
                [ "$attempts" -lt 300 ] || exit 15
                sleep 0.02
            done
            result='{}' ;;
        *) result='{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;
    esac
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#;

    fn launch(fixture: &Fixture, slot: &str) -> AgentProcessPlan {
        AgentProcessPlan {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                AGENT.into(),
                "fixture-agent".into(),
                slot.into(),
                fixture.config.home.to_str().unwrap().into(),
                fixture.root.to_str().unwrap().into(),
            ],
            env: BTreeMap::new(),
        }
    }

    async fn retained_batch() -> (
        Fixture,
        Arc<Supervisor>,
        FencedRequest<RestoreAndReopenBatchPayload>,
    ) {
        let mut fixture = Fixture::new();
        let original = fixture.start_before_sweeper().await;
        let install = fixture.request(&original, 1, bootstrap(11, vec![]));
        let initialized: BootstrapRuntimeResponse =
            receipt(&original, BOOTSTRAP_RUNTIME_PATH, &install).await;
        let workspace = initialized.receipt.default_workspace;
        let mut agents = Vec::new();
        for (index, name) in ["left", "bad", "right"].into_iter().enumerate() {
            let slot = AgentSlot::new(name);
            let launch = launch(&fixture, name);
            let mut open = fixture.request(
                &original,
                2,
                OpenAgentCompletePayload {
                    rt_op_id: format!("{:064x}", 20 + index),
                    resources: AgentResourcePlan {
                        agent_id: slot.clone(),
                        worktree: WorktreeTarget {
                            workspace: workspace.name.clone(),
                            name: name.into(),
                        },
                        base: workspace.resolved_commit.clone(),
                        files: vec![],
                        symlinks: vec![],
                        skills: vec![],
                    },
                    launch: launch.clone(),
                },
            );
            open.provenance.as_mut().unwrap().workspace_id = Some(workspace.workspace_id.clone());
            let opened: OpenAgentCompleteResponse =
                receipt(&original, OPEN_AGENT_COMPLETE_PATH, &open).await;
            let mut stop = fixture.request(
                &original,
                3,
                StopAgentPayload {
                    rt_op_id: format!("{:064x}", 30 + index),
                    slot: slot.clone(),
                },
            );
            stop.provenance.as_mut().unwrap().workspace_id = Some(workspace.workspace_id.clone());
            let response: ControlResponse = receipt(
                &original,
                "/runtime/control",
                &ControlRequest::StopAgent(stop),
            )
            .await;
            let ControlResponse::StopAgent(stopped) = response else {
                panic!("missing strict Stop receipt");
            };
            assert_eq!(stopped.receipt.live_processes, 0);
            agents.push(ReopenAgent {
                agent_id: slot,
                conversation_id: opened.receipt.conversation_id,
                cwd: opened.receipt.resources.worktree_path,
                home: opened.receipt.resources.home,
                launch,
            });
        }
        drop(original);

        let deleted = fixture.config.home.join("deleted-project");
        std::fs::create_dir_all(deleted.join(".git/info")).unwrap();
        std::fs::write(
            deleted.join(".git/info/cma-workspace-id"),
            b"retired-workspace",
        )
        .unwrap();
        fixture.config.generation += 1;
        // The test inspects the rename before the background sweeper reclaims it.
        let successor = fixture.start_before_sweeper().await;
        let request = fixture.request(
            &successor,
            4,
            RestoreAndReopenBatchPayload {
                rt_op_id: format!("{:064x}", 40),
                credential: credential(),
                pending_dir_tombstones: vec![RetainedDirectoryTombstone {
                    home_identity: fixture.config.home_identity.clone().unwrap(),
                    incarnation_id: "retired-workspace".into(),
                    path: deleted.to_str().unwrap().into(),
                }],
                agents,
            },
        );
        (fixture, successor, request)
    }

    #[tokio::test]
    async fn v4_restore_tombstones_precede_concurrent_reopen() {
        let (fixture, supervisor, request) = retained_batch().await;
        let response: RestoreAndReopenBatchResponse =
            receipt(&supervisor, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
        validate_reopen_batch_receipt(&request, &response).unwrap();
        assert!(!fixture.config.home.join("deleted-project").exists());
        let mut entries = std::fs::read_dir(fixture.config.home.join(".trash")).unwrap();
        let directory = entries.next().unwrap().unwrap().path();
        assert_eq!(
            std::fs::read(directory.join(".git/info/cma-workspace-id")).unwrap(),
            b"retired-workspace"
        );
        assert_eq!(std::fs::read(fixture.root.join("left")).unwrap(), b"load\n");
        assert_eq!(
            std::fs::read(fixture.root.join("right")).unwrap(),
            b"load\n"
        );
    }

    #[tokio::test]
    async fn v4_restore_one_bad_session_keeps_two_original_conversations() {
        let (fixture, supervisor, request) = retained_batch().await;
        let response: RestoreAndReopenBatchResponse =
            receipt(&supervisor, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
        validate_reopen_batch_receipt(&request, &response).unwrap();
        let [AgentReopenOutcome::Reopened(left), AgentReopenOutcome::AgentFault(bad), AgentReopenOutcome::Reopened(right)] =
            response.receipt.agents.as_slice()
        else {
            panic!("expected two healthy slots and an isolated bad slot");
        };
        assert_eq!(
            left.conversation_id,
            request.request.agents[0].conversation_id
        );
        assert_eq!(
            right.conversation_id,
            request.request.agents[2].conversation_id
        );
        assert_eq!(bad.agent_id.as_str(), "bad");
        assert!(supervisor.bridge("bad").await.is_none());
        assert!(fixture.config.agent_home("bad").is_dir());
    }

    #[tokio::test]
    async fn v4_batch_reply_loss_cannot_reopen_an_agent_twice() {
        let (fixture, supervisor, mut request) = retained_batch().await;
        let first: RestoreAndReopenBatchResponse =
            receipt(&supervisor, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
        let left = supervisor.bridge("left").await.unwrap();
        request.authority_fence = 5;
        let replay: RestoreAndReopenBatchResponse =
            receipt(&supervisor, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
        validate_reopen_batch_receipt(&request, &replay).unwrap();
        assert_eq!(replay.receipt, first.receipt);
        assert_eq!(replay.authority_fence, 5);
        assert!(Arc::ptr_eq(
            &left,
            &supervisor.bridge("left").await.unwrap()
        ));
        for slot in ["left", "right", "bad"] {
            assert_eq!(std::fs::read(fixture.root.join(slot)).unwrap(), b"load\n");
        }
    }

    #[tokio::test]
    async fn old_workspace_tombstone_keeps_a_same_name_successor() {
        let fixture = Fixture::new();
        let supervisor = fixture.start().await;
        let workspace = fixture.config.home.join("reused-name");
        let marker = workspace.join(".git/info/cma-workspace-id");
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(&marker, b"new-incarnation").unwrap();
        let old = RetainedDirectoryTombstone {
            home_identity: fixture.config.home_identity.clone().unwrap(),
            incarnation_id: "old-incarnation".into(),
            path: workspace.to_str().unwrap().into(),
        };
        let operation = format!("{:064x}", 50);
        apply_tombstones(&fixture.config, &operation, &[old], &[]).unwrap();
        assert_eq!(std::fs::read(marker).unwrap(), b"new-incarnation");
        drop(supervisor);
    }
}
