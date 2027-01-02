#[path = "open_completion_digest.rs"]
mod digest;

use std::collections::HashSet;
use std::sync::{Arc, Mutex as StdMutex, MutexGuard};

pub use cma_codex_acp::OpenKind;
use cma_codex_acp::{
    can_install_open_session, carry_open_record, counted_native_open, generation_target,
    keep_open_record, loaded_inventory_empty, native_open_effects, native_work_blocks_open,
    needs_loaded_inventory, open_query, plan_close_open, plan_finish_open, plan_native_open,
    queued_session_valid, read_open_record, record_native_result, record_workspace_matches,
    release_open_slot, reserve_open_slot, CompletedOpen, NativeOpenPlan, OpenFinish,
    OpenFinishEvidence, OpenQuery, OpenSessionObservation, PendingOpen, SessionVersion,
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
        let eligible = record_workspace_matches(&binding.cwd, Some(cwd))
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
        let Some(cfg_read) = cfg_read else {
            if let Some(current) = self.lock().opening.as_mut() {
                current.eligible = false;
            }
            return None;
        };
        let eligible = record_workspace_matches(&binding.cwd, Some(cwd))
            && servers_match_config(&binding, &cfg_read, config)
            && loaded_empty;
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

    // finish_open_consumes_once_and_preserves_record_order records the live probe and publication.
    // formal: core — Execute the exact open completion plan under the original mutex. | bridge_open_rules::plan_finish_open
    pub fn finish_open(
        &self,
        session_id: &str,
        probe: impl Fn(&str) -> SessionProbe,
        process_alive: bool,
    ) {
        let mut inner = self.lock();
        let evidence = if inner.opening.is_some() {
            OpenFinishEvidence::Unprobed
        } else {
            OpenFinishEvidence::Absent
        };
        let OpenFinish::Probe =
            plan_finish_open(evidence, process_alive, inner.dead, 0, MAX_RECORDS, &[])
        else {
            return;
        };
        let current = inner.opening.take().expect("the planned opening is held");
        let state = probe(session_id);
        let opened = current.binding.as_ref().map(|binding| CompletedOpen {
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
        });
        let order: Vec<_> = inner.record_order.iter().map(String::as_str).collect();
        let OpenFinish::Publish {
            workspace,
            evict_front,
            retain,
        } = plan_finish_open(
            OpenFinishEvidence::Probed {
                opening: opened,
                session: OpenSessionObservation {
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
            },
            process_alive,
            inner.dead,
            inner.records.len(),
            MAX_RECORDS,
            &order,
        )
        else {
            return;
        };
        let removed = evict_front.map(|index| order[index].to_owned());
        let snapshot_cwd = workspace.to_owned();
        let binding = current
            .binding
            .expect("publication requires the original binding");
        if let Some(removed) = removed {
            inner.records.remove(&removed);
        }
        let mut retained = retain.into_iter().peekable();
        let mut position = 0;
        inner.record_order.retain(|_| {
            let at = position;
            position += 1;
            retained.next_if_eq(&at).is_some()
        });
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

#[cfg(test)]
mod finish_tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn finish_open_consumes_once_and_preserves_record_order() {
        let completion = OpenCompletion::new();
        let probes = Cell::new(0);
        let probe = |session: &str| {
            assert_eq!(session, "thread");
            probes.set(probes.get() + 1);
            SessionProbe {
                exists: true,
                closing: false,
                cwd: Some("/repo".into()),
                generation: 3,
                instance_id: 7,
            }
        };
        completion.finish_open("thread", probe, true);
        assert_eq!(probes.get(), 0);
        completion.begin_open(OpenKind::New, &json!({}), probe, true);
        completion.finish_open("thread", probe, true);
        completion.finish_open("thread", probe, true);
        assert_eq!(probes.get(), 1);
        assert!(completion.lock().records.is_empty());

        let servers = [json!({
            "name": "cma_access",
            "type": "http",
            "url": "https://example.invalid/mcp",
        })];
        let expected_digest = binding_digest("/repo", &servers).unwrap();
        completion.begin_open(
            OpenKind::New,
            &json!({"cwd": "/repo", "mcpServers": servers}),
            probe,
            true,
        );
        {
            let mut inner = completion.lock();
            let opening = inner.opening.as_mut().unwrap();
            assert_eq!(opening.binding.as_ref().unwrap().digest, expected_digest);
            opening.session_id = Some("thread".into());
            opening.native_session_id = Some("thread".into());
            opening.installed_instance = Some(7);
            opening.eligible = true;
            opening.native_complete = true;
            opening.native_calls = 1;
            opening.installs = 1;
            for index in 0..MAX_RECORDS {
                let session = format!("record-{index}");
                inner.record_order.push_back(session.clone());
                inner.records.insert(
                    session.clone(),
                    OpenRecord {
                        session_id: session,
                        instance_id: 1,
                        snapshot_cwd: "/previous".into(),
                        digest: "previous".into(),
                        session_generation: 2,
                        open_generation: "previous".into(),
                    },
                );
            }
            inner.record_order.insert(2, "thread".into());
        }
        completion.finish_open("thread", probe, true);
        completion.finish_open("thread", probe, true);
        assert_eq!(probes.get(), 2);

        let inner = completion.lock();
        assert!(!inner.records.contains_key("record-0"));
        assert_eq!(inner.records.len(), MAX_RECORDS);
        assert_eq!(
            inner.record_order.iter().cloned().collect::<Vec<_>>(),
            (1..MAX_RECORDS)
                .map(|index| format!("record-{index}"))
                .chain(["thread".into()])
                .collect::<Vec<_>>()
        );
        let record = inner.records.get("thread").unwrap();
        assert_eq!(record.session_generation, 3);
        assert_eq!(record.instance_id, 7);
        assert_eq!(record.snapshot_cwd, "/repo");
        assert_eq!(record.digest, expected_digest);
        assert!(Uuid::parse_str(&record.open_generation).is_ok());
    }
}
