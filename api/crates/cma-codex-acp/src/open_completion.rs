#[path = "open_completion_digest.rs"]
mod digest;

use std::collections::HashSet;
use std::sync::{Arc, Mutex as StdMutex, MutexGuard};

pub use cma_codex_acp::OpenKind;
use cma_codex_acp::{
    can_install_open_session, carry_open_record, counted_native_open, evict_open_record,
    generation_target, keep_open_record, loaded_inventory_empty, matching_open_config,
    native_open_effects, native_work_blocks_open, needs_loaded_inventory, open_advance_evidence,
    open_inventory_evidence, open_query, open_queue_binding, open_ticket_reservation,
    plan_close_open, plan_native_open, publish_open_workspace, queued_session_valid,
    queued_ticket_index, read_open_record, record_native_result, release_open_slot,
    reserve_open_slot, CompletedOpen, NativeOpenPlan, OpenInventoryEvidence, OpenQuery,
    OpenSessionObservation, PendingOpen, QueuedTarget, SessionVersion, TicketReservation,
};
use serde_json::{json, Value};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};
use uuid::Uuid;

use crate::codex_proc::CodexProc;
use crate::jsonrpc::RpcError;

#[cfg(test)]
pub use digest::{binding_digest, canonical_json};
use digest::{
    parse_challenge, parse_read_params, servers_match_config, ActiveOpen, OpenInner, OpenRecord,
    MAX_CLOSED_IDS, MAX_QUEUED, MAX_RECORDS,
};
pub use digest::{snapshot, BindingSnapshot, SessionProbe, EVIDENCE_TIMEOUT};

pub struct OpenCompletion {
    process_nonce: String,
    queue_lock: Arc<AsyncMutex<()>>,
    inner: StdMutex<OpenInner>,
}

pub struct ExclusiveGuard {
    _lock: OwnedMutexGuard<()>,
    completion: Arc<OpenCompletion>,
}

impl Drop for ExclusiveGuard {
    // formal: core — Release the queue reservation through the saturating count rule. | bridge_open_rules::release_open_slot
    fn drop(&mut self) {
        let mut inner = self.completion.lock();
        inner.queued = release_open_slot(inner.queued);
    }
}

pub struct NativeWorkGuard {
    completion: Arc<OpenCompletion>,
}

impl Drop for NativeWorkGuard {
    // formal: core — Release the native work reservation through the saturating count rule. | bridge_open_rules::release_open_slot
    fn drop(&mut self) {
        let mut inner = self.completion.lock();
        inner.native_work_in_flight = release_open_slot(inner.native_work_in_flight);
    }
}

impl OpenCompletion {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            process_nonce: Uuid::new_v4().to_string(),
            queue_lock: Arc::new(AsyncMutex::new(())),
            inner: StdMutex::new(OpenInner::new()),
        })
    }

    fn lock(&self) -> MutexGuard<'_, OpenInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub async fn exclusive(
        self: &Arc<Self>,
        target_session: Option<&str>,
        probe: impl Fn(&str) -> SessionProbe,
    ) -> Result<ExclusiveGuard, RpcError> {
        let ticket_id = {
            let mut inner = self.lock();
            let Some(queued) = reserve_open_slot(inner.queued, MAX_QUEUED) else {
                return Err(RpcError::internal_error("Open queue capacity exceeded"));
            };
            inner.queued = queued;
            match open_ticket_reservation(target_session, inner.next_ticket_id) {
                TicketReservation::Untargeted => None,
                TicketReservation::Targeted { session, ticket } => {
                    let state = probe(session);
                    inner.next_ticket_id += 1;
                    inner.queued_targets.push(QueuedTarget {
                        ticket_id: ticket,
                        session_id: session.to_owned(),
                        instance_id: state.instance_id,
                        generation: state.generation,
                        invalid: state.closing,
                    });
                    Some(ticket)
                }
            }
        };

        let lock = Arc::clone(&self.queue_lock).lock_owned().await;

        if let Some((sid, tid)) = open_queue_binding(target_session, ticket_id) {
            let target = {
                let mut inner = self.lock();
                queued_ticket_index(&inner.queued_targets, tid)
                    .map(|index| inner.queued_targets.remove(index))
            };
            if let Some(target) = target {
                let now = probe(sid);
                if !queued_session_valid(
                    target.invalid,
                    now.closing,
                    SessionVersion {
                        generation: target.generation,
                        instance: target.instance_id,
                    },
                    SessionVersion {
                        generation: now.generation,
                        instance: now.instance_id,
                    },
                ) {
                    let mut inner = self.lock();
                    inner.queued = release_open_slot(inner.queued);
                    return Err(RpcError::invalid_request(
                        "Session changed while operation was queued",
                    ));
                }
            }
        }
        Ok(ExclusiveGuard {
            _lock: lock,
            completion: Arc::clone(self),
        })
    }

    pub fn begin_open(
        &self,
        kind: OpenKind,
        params: &Value,
        probe: impl Fn(&str) -> SessionProbe,
        process_alive: bool,
    ) {
        let binding = snapshot(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let requested_generation =
            generation_target(kind, session_id.as_deref()).map(|sid| probe(sid).generation);
        let mut inner = self.lock();
        let carried = session_id.as_deref().and_then(|sid| {
            let prev = inner.records.remove(sid)?;
            inner.record_order.retain(|id| keep_open_record(id, sid));
            if inner.record_live(&prev, &probe, process_alive)
                && carry_open_record(binding.as_ref().map(|b| b.digest.as_str()), &prev.digest)
            {
                Some(prev)
            } else {
                None
            }
        });
        let invalid = native_work_blocks_open(inner.native_work_in_flight);
        inner.opening = Some(ActiveOpen {
            kind,
            session_id,
            binding,
            carried,
            invalid,
            closed_ids: HashSet::new(),
            installs: 0,
            native_calls: 0,
            native_complete: false,
            native_session_id: None,
            installed_instance: None,
            eligible: false,
            requested_generation,
        });
    }

    // formal: blocked — The mutex and collection calls stay outside Verus. native_open_effects, keep_open_record, plan_native_open and counted_native_open prove the exact effects. | native_open_completion_plan_preserves_the_bound_session
    pub fn prepare_native_open(
        &self,
        native_kind: OpenKind,
        thread_id: Option<&str>,
        process_alive: bool,
    ) -> Option<(OpenKind, BindingSnapshot, Option<OpenRecord>)> {
        let mut inner = self.lock();
        let effects = native_open_effects(thread_id, process_alive, inner.dead);
        if let Some(tid) = effects.remove_thread {
            inner.records.remove(tid);
            inner.record_order.retain(|id| keep_open_record(id, tid));
        }
        let current = inner.opening.as_mut()?;
        let pending = PendingOpen {
            kind: current.kind,
            thread_id: current.session_id.as_deref(),
            native_calls: current.native_calls,
            invalid: current.invalid,
            binding: current.binding.as_ref(),
            carried: current.carried.as_ref(),
        };
        match plan_native_open(pending, native_kind, thread_id, effects.alive) {
            NativeOpenPlan::Invalidate => {
                current.invalid = true;
                None
            }
            NativeOpenPlan::Count(evidence) => {
                current.native_calls = counted_native_open(current.native_calls);
                evidence.map(|(kind, binding, carried)| (kind, binding.clone(), carried.cloned()))
            }
        }
    }

    pub fn apply_new_eligibility(
        &self,
        binding: &BindingSnapshot,
        cwd: &str,
        config: &Value,
        cfg_read: Option<&Value>,
    ) {
        let eligible = matching_open_config(&binding.cwd, cwd, cfg_read)
            .is_some_and(|observed| servers_match_config(binding, observed, config));
        if let Some(current) = self.lock().opening.as_mut() {
            current.eligible = eligible;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn verify_native_open(
        &self,
        native_kind: OpenKind,
        thread_id: Option<&str>,
        cwd: &str,
        config: &Value,
        codex: &CodexProc,
        probe: impl Fn(&str) -> SessionProbe + Send + Sync,
        process_alive: bool,
    ) -> Option<Value> {
        let (kind, binding, carried) =
            self.prepare_native_open(native_kind, thread_id, process_alive)?;
        let need_loaded_list = needs_loaded_inventory(kind, false)
            && needs_loaded_inventory(
                kind,
                carried
                    .as_ref()
                    .is_some_and(|prev| self.lock().record_live(prev, &probe, process_alive)),
            );
        let cfg_fut = async {
            tokio::time::timeout(
                EVIDENCE_TIMEOUT,
                codex.send_request("config/read", json!({ "includeLayers": false })),
            )
            .await
            .ok()
            .and_then(Result::ok)
        };
        let loaded_fut = async {
            if !need_loaded_list {
                return true;
            }
            tokio::time::timeout(
                EVIDENCE_TIMEOUT,
                codex.send_request("thread/loaded/list", json!({ "limit": 128 })),
            )
            .await
            .ok()
            .and_then(Result::ok)
            .is_some_and(|inv| {
                loaded_inventory_empty(
                    inv.get("data").and_then(Value::as_array).map(Vec::len),
                    inv.get("nextCursor").is_none_or(Value::is_null),
                )
            })
        };
        let (cfg_read, loaded_empty) = tokio::join!(cfg_fut, loaded_fut);
        let OpenInventoryEvidence::Read(observed_config) =
            open_inventory_evidence(cfg_read.as_ref())
        else {
            if let Some(current) = self.lock().opening.as_mut() {
                current.eligible = false;
            }
            return None;
        };
        let eligible = matching_open_config(&binding.cwd, cwd, Some(observed_config))
            .filter(|observed| servers_match_config(&binding, observed, config));
        let eligible = open_advance_evidence(eligible, loaded_empty).is_some();
        if let Some(current) = self.lock().opening.as_mut() {
            current.eligible = eligible;
        }
        cfg_read
    }

    pub fn record_native_open_result(
        &self,
        native_session_id: Option<&str>,
        returned_cwd: Option<&str>,
    ) {
        let mut inner = self.lock();
        let Some(current) = inner.opening.as_mut() else {
            return;
        };
        let result = record_native_result(
            current.session_id.as_deref(),
            native_session_id,
            current.binding.as_ref().map(|b| b.cwd.as_str()),
            returned_cwd,
        );
        current.native_session_id = native_session_id.map(str::to_owned);
        current.native_complete = result.complete;
        if current.session_id.is_none() {
            current.session_id = result.session.map(str::to_owned);
        }
        if current
            .session_id
            .as_deref()
            .is_some_and(|sid| current.closed_ids.contains(sid))
        {
            current.invalid = true;
        }
    }

    pub fn installing(&self, session_id: &str, instance_id: u64) {
        let mut inner = self.lock();
        inner.records.remove(session_id);
        inner
            .record_order
            .retain(|id| keep_open_record(id, session_id));
        let Some(current) = inner.opening.as_mut() else {
            return;
        };
        if !can_install_open_session(current.session_id.as_deref(), session_id) {
            current.invalid = true;
            return;
        }
        current.session_id = Some(session_id.to_owned());
        current.installed_instance = Some(instance_id);
        current.installs += 1;
        if current.closed_ids.contains(session_id) {
            current.invalid = true;
        }
    }

    // formal: core — Read the current open and the session probe, then publish only the authorized completion workspace. | bridge_open_rules::publish_open_workspace
    pub fn finish_open(
        &self,
        session_id: &str,
        probe: impl Fn(&str) -> SessionProbe,
        process_alive: bool,
    ) {
        let mut inner = self.lock();
        let Some(current) = inner.opening.take() else {
            return;
        };
        let state = probe(session_id);
        let Some(binding) = current.binding else {
            return;
        };
        let Some(snapshot_cwd) = publish_open_workspace(
            CompletedOpen {
                session: current.session_id.as_deref(),
                native_session: current.native_session_id.as_deref(),
                requested_generation: current.requested_generation,
                installed_instance: current.installed_instance,
                binding_cwd: &binding.cwd,
                carried_cwd: current
                    .carried
                    .as_ref()
                    .map(|record| record.snapshot_cwd.as_str()),
                eligible: current.eligible,
                invalid: current.invalid,
                native_complete: current.native_complete,
                native_calls: current.native_calls,
                installs: current.installs,
            },
            OpenSessionObservation {
                id: session_id,
                cwd: state.cwd.as_deref(),
                version: SessionVersion {
                    generation: state.generation,
                    instance: state.instance_id,
                },
                exists: state.exists,
                closing: state.closing,
                closed_during_open: current.closed_ids.contains(session_id),
            },
            process_alive,
            inner.dead,
        ) else {
            return;
        };
        if evict_open_record(inner.records.len(), MAX_RECORDS) {
            if let Some(oldest) = inner.record_order.pop_front() {
                inner.records.remove(&oldest);
            }
        }
        inner
            .record_order
            .retain(|id| keep_open_record(id, session_id));
        inner.record_order.push_back(session_id.to_owned());
        inner.records.insert(
            session_id.to_owned(),
            OpenRecord {
                session_id: session_id.to_owned(),
                instance_id: state.instance_id,
                snapshot_cwd: snapshot_cwd.to_owned(),
                digest: binding.digest,
                session_generation: state.generation,
                open_generation: Uuid::new_v4().to_string(),
            },
        );
    }

    pub fn clear_opening(&self) {
        self.lock().opening = None;
    }

    // formal: core — Remove the exact session record and apply the checked closing decision to the active open. | bridge_open_rules::plan_close_open
    pub fn retire(&self, session_id: &str) {
        let mut inner = self.lock();
        inner.records.remove(session_id);
        inner
            .record_order
            .retain(|id| keep_open_record(id, session_id));
        for target in &mut inner.queued_targets {
            if !keep_open_record(&target.session_id, session_id) {
                target.invalid = true;
            }
        }
        if let Some(current) = inner.opening.as_mut() {
            let plan = plan_close_open(
                current.session_id.as_deref(),
                session_id,
                current.closed_ids.len(),
                MAX_CLOSED_IDS,
            );
            if plan.invalidate {
                current.invalid = true;
            }
            if plan.remember_closed_id {
                current.closed_ids.insert(session_id.to_owned());
            }
        }
    }

    pub fn retire_all(&self) {
        let mut inner = self.lock();
        inner.dead = true;
        inner.records.clear();
        inner.record_order.clear();
        for target in &mut inner.queued_targets {
            target.invalid = true;
        }
        if let Some(current) = inner.opening.as_mut() {
            current.invalid = true;
        }
    }

    pub fn prompt_starting(&self) {
        if let Some(current) = self.lock().opening.as_mut() {
            current.invalid = true;
        }
    }

    pub fn begin_native_work(self: &Arc<Self>) -> NativeWorkGuard {
        let mut inner = self.lock();
        inner.native_work_in_flight += 1;
        if let Some(current) = inner.opening.as_mut() {
            current.invalid = true;
        }
        NativeWorkGuard {
            completion: Arc::clone(self),
        }
    }

    pub fn handle_rpc(
        &self,
        params: &Value,
        probe: impl Fn(&str) -> SessionProbe,
        process_alive: bool,
    ) -> Result<Value, RpcError> {
        match open_query(params.get("action").and_then(Value::as_str)) {
            OpenQuery::Support => Ok(json!({ "supported": true, "version": 1, "current": true })),
            OpenQuery::Current => {
                let challenge = parse_challenge(params)?;
                let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                let sessions: Vec<Value> = inner
                    .record_order
                    .iter()
                    .filter_map(|sid| inner.records.get(sid))
                    .filter(|r| inner.record_live(r, &probe, process_alive))
                    .map(|r| json!({ "sessionId": r.session_id, "bindingDigest": r.digest }))
                    .collect();
                Ok(json!({
                    "version": 1, "challenge": challenge, "processNonce": self.process_nonce,
                    "opening": inner.opening.is_some(), "sessions": sessions
                }))
            }
            OpenQuery::Read => {
                let (session_id, digest, challenge) = parse_read_params(params)?;
                let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(r) = inner.records.get(session_id) {
                    if inner.record_live(r, &probe, process_alive)
                        && read_open_record(&r.digest, digest)
                    {
                        return Ok(json!({
                            "complete": true, "version": 1, "sessionId": session_id,
                            "challenge": challenge, "bindingDigest": r.digest,
                            "processNonce": self.process_nonce,
                            "openGeneration": r.open_generation,
                            "sessionGeneration": r.session_generation
                        }));
                    }
                }
                Ok(
                    json!({ "complete": false, "version": 1, "sessionId": session_id, "challenge": challenge }),
                )
            }
            OpenQuery::Invalid => Err(RpcError::invalid_params("Invalid open-completion action")),
        }
    }
}
