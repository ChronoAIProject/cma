#[path = "open_completion_digest.rs"]
mod digest;

use std::collections::HashSet;
use std::sync::{Arc, Mutex as StdMutex, MutexGuard};

pub use cma_codex_acp::OpenKind;
use cma_codex_acp::{
    counted_native_open, keep_open_record, native_open_effects, plan_native_open,
    queued_session_valid, NativeOpenPlan, PendingOpen, SessionVersion,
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
    QueuedTarget, MAX_CLOSED_IDS, MAX_QUEUED, MAX_RECORDS,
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
    fn drop(&mut self) {
        let mut inner = self.completion.lock();
        inner.queued = inner.queued.saturating_sub(1);
    }
}

pub struct NativeWorkGuard {
    completion: Arc<OpenCompletion>,
}

impl Drop for NativeWorkGuard {
    fn drop(&mut self) {
        let mut inner = self.completion.lock();
        inner.native_work_in_flight = inner.native_work_in_flight.saturating_sub(1);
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
            if inner.queued >= MAX_QUEUED {
                return Err(RpcError::internal_error("Open queue capacity exceeded"));
            }
            inner.queued += 1;
            target_session.map(|sid| {
                let p = probe(sid);
                let id = inner.next_ticket_id;
                inner.next_ticket_id += 1;
                inner.queued_targets.push(QueuedTarget {
                    ticket_id: id,
                    session_id: sid.to_owned(),
                    instance_id: p.instance_id,
                    generation: p.generation,
                    invalid: p.closing,
                });
                id
            })
        };

        let lock = Arc::clone(&self.queue_lock).lock_owned().await;

        if let (Some(sid), Some(tid)) = (target_session, ticket_id) {
            let target = {
                let mut inner = self.lock();
                inner
                    .queued_targets
                    .iter()
                    .position(|t| t.ticket_id == tid)
                    .map(|idx| inner.queued_targets.remove(idx))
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
                    inner.queued = inner.queued.saturating_sub(1);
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
        let requested_generation = match (kind, session_id.as_deref()) {
            (OpenKind::New, _) => None,
            (_, Some(sid)) => Some(probe(sid).generation),
            (_, None) => None,
        };
        let mut inner = self.lock();
        let carried = session_id.as_deref().and_then(|sid| {
            let prev = inner.records.remove(sid)?;
            inner.record_order.retain(|id| id != sid);
            if inner.record_live(&prev, &probe, process_alive)
                && binding.as_ref().is_some_and(|b| b.digest == prev.digest)
            {
                Some(prev)
            } else {
                None
            }
        });
        let invalid = inner.native_work_in_flight > 0;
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
        let eligible = cwd == binding.cwd
            && cfg_read.is_some_and(|r| servers_match_config(binding, r, config));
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
        let need_loaded_list = kind != OpenKind::New
            && !carried
                .as_ref()
                .is_some_and(|prev| self.lock().record_live(prev, &probe, process_alive));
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
                inv.get("data")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty)
                    && inv.get("nextCursor").is_none_or(Value::is_null)
            })
        };
        let (cfg_read, loaded_empty) = tokio::join!(cfg_fut, loaded_fut);
        let Some(cfg_read) = cfg_read else {
            if let Some(current) = self.lock().opening.as_mut() {
                current.eligible = false;
            }
            return None;
        };
        let eligible =
            cwd == binding.cwd && servers_match_config(&binding, &cfg_read, config) && loaded_empty;
        if let Some(current) = self.lock().opening.as_mut() {
            current.eligible = eligible;
        }
        Some(cfg_read)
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
        current.native_session_id = native_session_id.map(str::to_owned);
        current.native_complete = native_session_id.is_some()
            && current
                .binding
                .as_ref()
                .is_some_and(|b| returned_cwd == Some(b.cwd.as_str()));
        if current.session_id.is_none() {
            current.session_id = current.native_session_id.clone();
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
        inner.record_order.retain(|id| id != session_id);
        let Some(current) = inner.opening.as_mut() else {
            return;
        };
        if current
            .session_id
            .as_deref()
            .is_some_and(|e| e != session_id)
        {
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
        let gen_ok = current
            .requested_generation
            .is_none_or(|g| state.generation == g);
        let ok = current.eligible
            && !current.invalid
            && current.native_complete
            && current.native_calls == 1
            && current.installs == 1
            && current.session_id.as_deref() == Some(session_id)
            && current.native_session_id.as_deref() == Some(session_id)
            && state.exists
            && current.installed_instance == Some(state.instance_id)
            && state.cwd.as_deref() == Some(binding.cwd.as_str())
            && !current.closed_ids.contains(session_id)
            && !inner.dead
            && process_alive
            && !state.closing
            && gen_ok;
        if !ok {
            return;
        }
        let snapshot_cwd = current
            .carried
            .map(|c| c.snapshot_cwd)
            .unwrap_or(binding.cwd);
        if inner.records.len() >= MAX_RECORDS {
            if let Some(oldest) = inner.record_order.pop_front() {
                inner.records.remove(&oldest);
            }
        }
        inner.record_order.retain(|id| id != session_id);
        inner.record_order.push_back(session_id.to_owned());
        inner.records.insert(
            session_id.to_owned(),
            OpenRecord {
                session_id: session_id.to_owned(),
                instance_id: state.instance_id,
                snapshot_cwd,
                digest: binding.digest,
                session_generation: state.generation,
                open_generation: Uuid::new_v4().to_string(),
            },
        );
    }

    pub fn clear_opening(&self) {
        self.lock().opening = None;
    }

    pub fn retire(&self, session_id: &str) {
        let mut inner = self.lock();
        inner.records.remove(session_id);
        inner.record_order.retain(|id| id != session_id);
        for target in &mut inner.queued_targets {
            if target.session_id == session_id {
                target.invalid = true;
            }
        }
        if let Some(current) = inner.opening.as_mut() {
            if current.session_id.as_deref() == Some(session_id) {
                current.invalid = true;
            }
            if current.closed_ids.len() < MAX_CLOSED_IDS {
                current.closed_ids.insert(session_id.to_owned());
            } else {
                current.invalid = true;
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
        match params.get("action").and_then(Value::as_str) {
            Some("support") => Ok(json!({ "supported": true, "version": 1, "current": true })),
            Some("current") => {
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
            Some("read") => {
                let (session_id, digest, challenge) = parse_read_params(params)?;
                let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(r) = inner.records.get(session_id) {
                    if inner.record_live(r, &probe, process_alive) && r.digest == digest {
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
            _ => Err(RpcError::invalid_params("Invalid open-completion action")),
        }
    }
}
