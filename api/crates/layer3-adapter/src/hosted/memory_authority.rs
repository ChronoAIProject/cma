use std::collections::{BTreeMap, VecDeque};

use serde::{de::DeserializeOwned, Serialize};

use super::{mutations::MutationPayload, state, InMemoryHostedBackend, MemoryRuntime};
use crate::wire::v4::RuntimeIdentity;
use crate::wire::{FencedReceipt, FencedRequest};
use crate::{AdapterError, AgentSlot, RuntimeHandle};

const RECEIPTS_PER_SCOPE: usize = 256;

/// Runtime, workspace lineage and agent slot have independent fence sequences.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum MutationScope {
    Runtime,
    Workspace(String),
    Agent { workspace: String, slot: AgentSlot },
}

impl MutationScope {
    pub(super) fn agent<P>(request: &FencedRequest<P>, slot: &AgentSlot) -> crate::Result<Self> {
        Ok(Self::Agent {
            workspace: workspace_scope(request)?.to_owned(),
            slot: slot.clone(),
        })
    }
}

pub(super) fn workspace_scope<P>(request: &FencedRequest<P>) -> crate::Result<&str> {
    request
        .provenance
        .as_ref()
        .and_then(|provenance| provenance.workspace_id.as_ref())
        .filter(|workspace| state::safe_identity(workspace))
        .map(String::as_str)
        .ok_or_else(|| AdapterError::Rejected("slot mutation requires a parent workspace".into()))
}

#[derive(Debug, Clone, Default)]
pub(super) struct MutationLedger {
    scopes: BTreeMap<MutationScope, ScopeLedger>,
    receipts: BTreeMap<String, MutationReceipt>,
}

#[derive(Debug, Clone, Default)]
struct ScopeLedger {
    current_fence: u64,
    descendants_blocked: bool,
    admissions: u64,
    descendant_barrier: u64,
    origins: BTreeMap<&'static str, u64>,
    completion_order: VecDeque<String>,
}

#[derive(Debug, Clone)]
struct MutationReceipt {
    scope: MutationScope,
    action: &'static str,
    originating_fence: u64,
    fingerprint: String,
    admission_rank: u64,
    parent_barrier: u64,
    receiver: Option<RuntimeIdentity>,
    result: crate::Result<serde_json::Value>,
}

struct Admission<'a> {
    scope: MutationScope,
    action: &'static str,
    rt_op_id: &'a str,
    authority_fence: u64,
    originating_fence: u64,
    receiver: Option<RuntimeIdentity>,
    parent_superseded: bool,
}

impl MutationLedger {
    /// The caller holds the runtime lock from admission through completion.
    /// An exact replay may carry a newer envelope around the same terminal result.
    fn execute<T, R>(
        &mut self,
        admission: Admission<'_>,
        fingerprint: String,
        runtime: &mut T,
        preflight: impl FnOnce(&T) -> crate::Result<()>,
        replay: impl FnOnce(&T, &serde_json::Value) -> crate::Result<()>,
        effect: impl FnOnce(&mut T) -> crate::Result<R>,
    ) -> crate::Result<FencedReceipt<R>>
    where
        R: Serialize + DeserializeOwned,
    {
        let Admission {
            scope,
            action,
            rt_op_id,
            authority_fence,
            originating_fence,
            receiver,
            parent_superseded,
        } = admission;
        if authority_fence == 0
            || originating_fence == 0
            || originating_fence > authority_fence
            || !super::state::valid_sha256(rt_op_id)
        {
            return Err(AdapterError::Rejected(
                "invalid runtime mutation authority".into(),
            ));
        }
        let parent = match &scope {
            MutationScope::Agent { workspace, .. } => self
                .scopes
                .get(&MutationScope::Workspace(workspace.clone())),
            _ => None,
        };
        let parent_barrier = parent.map_or(0, |parent| parent.descendant_barrier);
        let parent_blocked = parent.is_some_and(|parent| parent.descendants_blocked);
        let scope_ledger = self.scopes.entry(scope.clone()).or_default();
        if authority_fence < scope_ledger.current_fence {
            return Err(AdapterError::StaleFence {
                current_fence: scope_ledger.current_fence,
            });
        }
        let superseded = || AdapterError::Rejected("runtime mutation parent was superseded".into());
        if parent_superseded || parent_blocked {
            return Err(superseded());
        }
        preflight(runtime)?;

        let cached = self.receipts.get(rt_op_id);
        let is_new = cached.is_none();
        if let Some(cached) = cached {
            if cached.scope != scope
                || cached.action != action
                || cached.originating_fence != originating_fence
                || cached.fingerprint != fingerprint
            {
                return Err(AdapterError::OperationIdentityConflict(
                    "runtime operation key was admitted with another payload".into(),
                ));
            }
            if cached.parent_barrier != parent_barrier
                || (matches!(scope, MutationScope::Workspace(_))
                    && (cached.admission_rank != scope_ledger.admissions
                        || (action == "remove_workspace" && !scope_ledger.descendants_blocked)))
            {
                return Err(superseded());
            }
            if cached.receiver == receiver {
                // A replay check can refuse a settled outcome after admitting its fence.
                scope_ledger.current_fence = authority_fence;
                if let Ok(stored) = &cached.result {
                    replay(runtime, stored)?;
                }
                tracing::debug!(
                    action,
                    authority_fence,
                    "replaying runtime mutation receipt"
                );
                let result = serde_json::from_value(cached.result.clone()?)
                    .map_err(|_| AdapterError::Rejected("invalid stored runtime receipt".into()))?;
                return Ok(FencedReceipt::new(authority_fence, result));
            }
            let successor_allowed =
                matches!(scope, MutationScope::Runtime)
                    && matches!(
                        action,
                        "bootstrap" | "bootstrap_prepared_runtime" | "restore_and_reopen_batch"
                    )
                    && authority_fence > scope_ledger.current_fence
                    && cached.receiver.as_ref().zip(receiver.as_ref()).is_some_and(
                        |(prior, next)| {
                            next.home_identity == prior.home_identity
                                && next.sandbox_id == prior.sandbox_id
                                && next.boot_id != prior.boot_id
                                && next.generation >= prior.generation
                        },
                    );
            if !successor_allowed {
                return Err(AdapterError::Rejected(
                    "runtime mutation was admitted on another receiver".into(),
                ));
            }
        } else if scope_ledger
            .origins
            .get(action)
            .is_some_and(|origin| originating_fence <= *origin)
        {
            return Err(AdapterError::Rejected(
                "runtime mutation is below the replay horizon".into(),
            ));
        }
        scope_ledger.current_fence = authority_fence;
        if is_new {
            scope_ledger.admissions += 1;
            scope_ledger.origins.insert(action, originating_fence);
        }
        tracing::debug!(action, authority_fence, "admitted runtime mutation");
        if action == "remove_workspace" {
            scope_ledger.descendants_blocked = true;
            scope_ledger.descendant_barrier += 1;
        }
        let result = effect(runtime).and_then(|receipt| {
            serde_json::to_value(&receipt)
                .map(|stored| (receipt, stored))
                .map_err(|_| AdapterError::Rejected("cannot encode runtime receipt".into()))
        });
        if action == "initialize_workspace" && result.is_ok() {
            scope_ledger.descendants_blocked = false;
        }
        let stored = match &result {
            Ok((_, receipt)) => Ok(receipt.clone()),
            Err(error) => Err(error.clone()),
        };
        self.receipts.insert(
            rt_op_id.to_owned(),
            MutationReceipt {
                scope,
                action,
                originating_fence,
                fingerprint,
                admission_rank: scope_ledger.admissions,
                parent_barrier,
                receiver,
                result: stored,
            },
        );
        scope_ledger.completion_order.retain(|key| key != rt_op_id);
        scope_ledger.completion_order.push_back(rt_op_id.to_owned());
        if scope_ledger.completion_order.len() > RECEIPTS_PER_SCOPE {
            if let Some(evicted) = scope_ledger.completion_order.pop_front() {
                self.receipts.remove(&evicted);
            }
        }
        result.map(|(receipt, _)| FencedReceipt::new(authority_fence, receipt))
    }
}

impl InMemoryHostedBackend {
    pub(super) async fn mutate<P, R>(
        &self,
        handle: &RuntimeHandle,
        scope: MutationScope,
        action: &'static str,
        envelope: &FencedRequest<P>,
        effect: impl FnOnce(&mut MemoryRuntime, &P) -> crate::Result<R>,
    ) -> crate::Result<FencedReceipt<R>>
    where
        P: MutationPayload + Sync,
        R: Serialize + DeserializeOwned,
    {
        let slot = match &scope {
            MutationScope::Agent { slot, .. } => Some(slot),
            _ => None,
        };
        state::check_authority(slot).await?;
        let mut runtimes = self.runtimes.lock().await;
        let runtime = runtimes
            .get_mut(handle)
            .ok_or_else(|| AdapterError::Unavailable("runtime is absent".into()))?;
        let provenance = envelope.provenance.as_ref().ok_or_else(|| {
            AdapterError::Rejected("runtime mutation requires receiver provenance".into())
        })?;
        if !matches!(scope, MutationScope::Agent { .. }) && provenance.workspace_id.is_some() {
            return Err(AdapterError::Rejected(
                "invalid runtime mutation target".into(),
            ));
        }
        let receiver = state::runtime_identity(runtime)?;
        if receiver != provenance.runtime {
            return Err(AdapterError::AccessRevoked);
        }
        let parent_superseded = match &scope {
            MutationScope::Agent { workspace, slot } => {
                let different_parent = runtime
                    .worktree_bindings
                    .get(slot)
                    .is_some_and(|binding| &binding.workspace_id != workspace)
                    || runtime
                        .purged_slots
                        .get(slot)
                        .is_some_and(|parent| parent != workspace);
                let planned_parent_changed = envelope
                    .request
                    .workspace_name()
                    .and_then(|name| runtime.workspaces.get(name))
                    .is_some_and(|actual| &actual.workspace_id != workspace);
                different_parent
                    || planned_parent_changed
                    || runtime.removed_workspaces.contains(workspace)
                    || (runtime.purged_slots.contains_key(slot)
                        && !matches!(action, "purge_agent_slot" | "stop_agent"))
            }
            MutationScope::Workspace(workspace) => {
                action != "remove_workspace" && runtime.removed_workspaces.contains(workspace)
            }
            _ => false,
        };
        let receiver = match action {
            "bootstrap"
            | "restore_and_reopen_batch"
            | "prepare_agent_resources"
            | "restart_agent"
            | "open_agent_complete"
            | "stop_agent"
            | "rotate_credential" => Some(receiver),
            _ => None,
        };
        let admission = Admission {
            scope,
            action,
            rt_op_id: envelope.request.rt_op_id(),
            authority_fence: envelope.authority_fence,
            originating_fence: provenance.originating_fence,
            receiver,
            parent_superseded,
        };
        // Move the ledger out under the lock so a synchronous effect can update
        // its runtime without borrowing the admission state.
        let fingerprint = envelope.request.fingerprint()?;
        state::require_current_authority()?;
        let mut ledger = std::mem::take(&mut runtime.ledger);
        let mut executed = false;
        let receipt = ledger.execute(
            admission,
            fingerprint,
            runtime,
            |runtime| envelope.request.before_admission(runtime),
            |runtime, receipt| envelope.request.validate_replay(runtime, receipt),
            |runtime| {
                executed = true;
                effect(runtime, &envelope.request)
            },
        );
        runtime.ledger = ledger;
        if executed && receipt.is_ok() && action == "restore_and_reopen_batch" {
            if let Some(effects) = self.applied_reopens.get() {
                effects.lock().unwrap().push((
                    envelope.request.rt_op_id().to_owned(),
                    provenance.runtime.clone(),
                ));
            }
        }
        if receipt.is_ok()
            && !executed
            && matches!(
                action,
                "open_agent_complete"
                    | "prepare_agent_resources"
                    | "restart_agent"
                    | "restore_and_reopen_batch"
            )
        {
            for agent in runtime.agents.values_mut().filter(|agent| {
                agent.running
                    && agent.boot_id == runtime.boot_id
                    && agent.rt_op_id == envelope.request.rt_op_id()
            }) {
                agent.accepted_fence = agent.accepted_fence.max(envelope.authority_fence);
            }
        }
        if executed
            && receipt.is_ok()
            && self
                .lost_lifecycle_responses
                .get()
                .is_some_and(|losses| losses.take(handle, envelope.request.rt_op_id()))
        {
            return Err(AdapterError::Unavailable(
                "runtime lifecycle response lost after effect".into(),
            ));
        }
        receipt
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::hosted::memory::lifecycle_tests::{bootstrap_request, fixture};
    use crate::wire::v4::BootstrapRuntimeRequest;
    use crate::SandboxAdapter;
    use serde_json::json;

    #[tokio::test]
    async fn legacy_restart_binding_is_refused_before_fence_or_replay_admission() {
        let (adapter, backend, handle, receiver) = fixture().await;
        let request = bootstrap_request(&receiver, "fixture-legacy-binding");
        let mut invalid = serde_json::to_value(&request).unwrap();
        invalid["authority_fence"] = json!(5);
        invalid["restart_runtime"] = json!({
            "runtime": {
                "sandbox_id": receiver.sandbox_id,
                "generation": receiver.generation,
                "home_identity": receiver.home_identity,
            },
            "boot_id": receiver.boot_id,
        });
        let invalid = serde_json::to_string(&invalid).unwrap();
        let expect_decode_refusal = || {
            let error = serde_json::from_str::<BootstrapRuntimeRequest>(&invalid).unwrap_err();
            assert!(error
                .to_string()
                .contains("unknown field `restart_runtime`"));
        };

        expect_decode_refusal();
        let snapshot = backend.snapshot(&handle).await.unwrap();
        assert!(snapshot.workspaces.is_empty());
        assert!(!snapshot.credential_delivered);

        let admitted = adapter.bootstrap_runtime(&handle, &request).await.unwrap();
        let snapshot = backend.snapshot(&handle).await.unwrap();
        assert_eq!(snapshot.workspaces.len(), 1);
        expect_decode_refusal();
        assert_eq!(
            adapter.bootstrap_runtime(&handle, &request).await.unwrap(),
            admitted
        );
        assert_eq!(backend.snapshot(&handle).await.unwrap(), snapshot);
    }

    #[test]
    fn workspace_lifecycle_replay_checks_both_rank_and_child_barrier() {
        let mut ledger = MutationLedger::default();
        let workspace = MutationScope::Workspace("workspace".into());
        let agent = MutationScope::Agent {
            workspace: "workspace".into(),
            slot: AgentSlot::new("agent"),
        };
        let mut execute = |scope, action, key: char, origin, fence| {
            ledger.execute(
                Admission {
                    scope,
                    action,
                    rt_op_id: &key.to_string().repeat(64),
                    authority_fence: fence,
                    originating_fence: origin,
                    receiver: None,
                    parent_superseded: false,
                },
                key.to_string(),
                &mut (),
                |_| Ok(()),
                |_, _| Ok(()),
                |_| Ok(()),
            )
        };
        execute(workspace.clone(), "initialize_workspace", 'a', 1, 1).unwrap();
        execute(agent.clone(), "install_skill", 'b', 1, 1).unwrap();
        execute(workspace.clone(), "remove_workspace", 'c', 2, 2).unwrap();
        assert!(execute(workspace.clone(), "initialize_workspace", 'a', 1, 4).is_err());
        execute(workspace.clone(), "initialize_workspace", 'd', 3, 3).unwrap();
        assert!(execute(workspace, "remove_workspace", 'c', 2, 4).is_err());
        assert!(execute(agent.clone(), "install_skill", 'b', 1, 2).is_err());
        execute(agent, "install_skill", 'e', 2, 2).unwrap();
    }

    #[test]
    fn evicted_receipts_cannot_execute_again_at_a_higher_authority() {
        let mut ledger = MutationLedger::default();
        for origin in 1..=257_u64 {
            let effect = ledger.execute(
                Admission {
                    scope: MutationScope::Runtime,
                    action: "test",
                    rt_op_id: &format!("{origin:064x}"),
                    authority_fence: origin,
                    originating_fence: origin,
                    receiver: None,
                    parent_superseded: false,
                },
                origin.to_string(),
                &mut (),
                |_| Ok(()),
                |_, _| Ok(()),
                |_| Ok(origin),
            );
            assert_eq!(effect, Ok(FencedReceipt::new(origin, origin)));
        }

        let replay = |ledger: &mut MutationLedger, origin: u64| {
            ledger.execute(
                Admission {
                    scope: MutationScope::Runtime,
                    action: "test",
                    rt_op_id: &format!("{origin:064x}"),
                    authority_fence: 258,
                    originating_fence: origin,
                    receiver: None,
                    parent_superseded: false,
                },
                origin.to_string(),
                &mut (),
                |_| Ok(()),
                |_, _| Ok(()),
                |_| -> crate::Result<u64> { panic!("replay must never run the effect") },
            )
        };
        assert_eq!(ledger.receipts.len(), RECEIPTS_PER_SCOPE);
        assert!(matches!(
            replay(&mut ledger, 1),
            Err(AdapterError::Rejected(_))
        ));
        assert_eq!(replay(&mut ledger, 2), Ok(FencedReceipt::new(258, 2)));
    }
}
