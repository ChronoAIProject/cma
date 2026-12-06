//! Correlated per-phase spans for runtime Restart reopen, gate holds, and ACP startup.
use std::future::Future;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use layer3_adapter::wire::v4::MutationRefusal;
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use tokio::sync::{Mutex as AsyncMutex, MutexGuard as AsyncMutexGuard};

use crate::mutation_ledger::{Fenced, MutationPermit};

fn monotonic_us() -> u64 {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    let origin = ORIGIN.get_or_init(Instant::now);
    origin.elapsed().as_micros().min(u128::from(u64::MAX)) as u64
}

pub(crate) fn sha256_hex(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

#[derive(Clone)]
struct ReopenContext {
    operation_digest: String,
    slot_digest: String,
    boot: String,
    runtime_generation: u64,
    fence: u64,
    originating_fence: u64,
}

tokio::task_local! {
    static ACTIVE_REOPEN: ReopenContext;
    static LEDGER_DECISION: Mutex<Option<&'static str>>;
}

pub(crate) async fn scope_ledger_decision<F: Future>(
    future: F,
) -> (F::Output, Option<&'static str>) {
    LEDGER_DECISION
        .scope(Mutex::new(None), async move {
            let output = future.await;
            let decision = LEDGER_DECISION.with(|slot| *slot.lock().unwrap());
            (output, decision)
        })
        .await
}

pub(crate) fn record_ledger_decision(started: bool) {
    let label = if started { "in_flight" } else { "new" };
    let _ = LEDGER_DECISION.try_with(|slot| {
        *slot.lock().unwrap() = Some(label);
    });
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_receive(
    action: &str,
    boot: &str,
    runtime_generation: u64,
    operation: &str,
    slot: Option<&str>,
    fence: u64,
    originating_fence: Option<u64>,
    owner_epoch: Option<u64>,
) {
    if action != "restart_agent" {
        return;
    }
    let operation_digest = sha256_hex(operation);
    let slot_digest = slot.map(sha256_hex);
    tracing::info!(
        target: "runtime_restart_trace",
        phase = "restart_receive",
        operation_digest = %operation_digest,
        slot_digest = slot_digest.as_deref(),
        boot,
        runtime_generation,
        write_fence = fence,
        originating_fence,
        owner_epoch,
        monotonic_us = monotonic_us(),
        outcome = "received",
        "Runtime received RestartAgent mutation"
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_ack<R>(
    action: &str,
    boot: &str,
    runtime_generation: u64,
    operation: &str,
    slot: Option<&str>,
    fence: u64,
    originating_fence: Option<u64>,
    owner_epoch: Option<u64>,
    replayed: bool,
    recorded_decision: Option<&'static str>,
    started: Instant,
    result: &Fenced<R>,
) {
    if action != "restart_agent" {
        return;
    }
    let ledger_decision = if replayed {
        "replay"
    } else if let Some(decision) = recorded_decision {
        decision
    } else {
        "refused"
    };
    let (outcome, reason): (&'static str, Option<&str>) = match result {
        Ok(Ok(_)) => ("ok", None),
        Ok(Err(MutationRefusal::StaleFence { .. })) => ("refused", Some("stale_fence")),
        Err(error) => ("error", Some(error.code.as_str())),
    };
    let operation_digest = sha256_hex(operation);
    let slot_digest = slot.map(sha256_hex);
    tracing::info!(
        target: "runtime_restart_trace",
        phase = "restart_ack",
        operation_digest = %operation_digest,
        slot_digest = slot_digest.as_deref(),
        boot,
        runtime_generation,
        write_fence = fence,
        originating_fence,
        owner_epoch,
        ledger_decision,
        replayed,
        elapsed_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        elapsed_us = started.elapsed().as_micros().min(u128::from(u64::MAX)) as u64,
        monotonic_us = monotonic_us(),
        outcome,
        reason,
        "Runtime RestartAgent mutation ACK ready"
    );
}

pub(crate) async fn scope_reopen<T, F>(
    supervisor: &crate::supervisor::Supervisor,
    permit: &MutationPermit,
    operation: &str,
    slot: &str,
    future: F,
) -> Fenced<T>
where
    F: Future<Output = Fenced<T>>,
{
    let ctx = ReopenContext {
        operation_digest: sha256_hex(operation),
        slot_digest: sha256_hex(slot),
        boot: supervisor.boot_id().to_owned(),
        runtime_generation: supervisor.runtime_generation(),
        fence: permit.accepted_fence(),
        originating_fence: permit.originating_fence(),
    };
    let started = Instant::now();
    ACTIVE_REOPEN
        .scope(ctx, async move {
            let result = future.await;
            let outcome = match &result {
                Ok(Ok(_)) => "ok",
                Ok(Err(_)) => "stale_fence",
                Err(_) => "error",
            };
            emit_phase_outcome("reopen_complete", started, outcome, None);
            result
        })
        .await
}

pub(crate) fn phase(phase: &'static str, started: Instant, ok: bool) {
    emit_phase_outcome(phase, started, if ok { "ok" } else { "error" }, None);
}

pub(crate) async fn timed_fenced<T, F>(phase: &'static str, future: F) -> Fenced<T>
where
    F: Future<Output = Fenced<T>>,
{
    let started = Instant::now();
    let result = future.await;
    let outcome = match &result {
        Ok(Ok(_)) => "ok",
        Ok(Err(_)) => "stale_fence",
        Err(_) => "error",
    };
    emit_phase_outcome(phase, started, outcome, None);
    result
}

pub(crate) async fn timed_result<T, E, F>(phase: &'static str, future: F) -> Result<T, E>
where
    F: Future<Output = Result<T, E>>,
{
    let started = Instant::now();
    let result = future.await;
    emit_phase_outcome(
        phase,
        started,
        if result.is_ok() { "ok" } else { "error" },
        None,
    );
    result
}

fn emit_phase_outcome(
    phase: &'static str,
    started: Instant,
    outcome: &'static str,
    reason: Option<&'static str>,
) {
    let _ = ACTIVE_REOPEN.try_with(|ctx| {
        let elapsed = started.elapsed();
        tracing::info!(
            target: "runtime_restart_trace",
            phase,
            operation_digest = %ctx.operation_digest,
            slot_digest = %ctx.slot_digest,
            boot = %ctx.boot,
            runtime_generation = ctx.runtime_generation,
            write_fence = ctx.fence,
            originating_fence = ctx.originating_fence,
            elapsed_ms = elapsed.as_millis().min(u128::from(u64::MAX)) as u64,
            elapsed_us = elapsed.as_micros().min(u128::from(u64::MAX)) as u64,
            monotonic_us = monotonic_us(),
            outcome,
            reason,
            "Runtime reopen phase completed"
        );
    });
}

/// Measure `worktree_gate -> spawn_slot_gate` wait and hold durations without
/// changing lock acquisition or drop ordering (`_spawn` drops before `_worktree`).
pub(crate) struct SlotGates<'a> {
    _spawn: AsyncMutexGuard<'a, ()>,
    _worktree: AsyncMutexGuard<'a, ()>,
    action: &'static str,
    worktree_wait_ms: u64,
    spawn_wait_ms: u64,
    worktree_acquired: Instant,
    spawn_acquired: Instant,
}

impl<'a> SlotGates<'a> {
    pub(crate) async fn acquire(
        action: &'static str,
        worktree_gate: &'a AsyncMutex<()>,
        spawn_slot_gate: &'a AsyncMutex<()>,
    ) -> Self {
        let wt_start = Instant::now();
        let worktree = worktree_gate.lock().await;
        let worktree_acquired = Instant::now();
        let worktree_wait_ms = worktree_acquired
            .duration_since(wt_start)
            .as_millis()
            .min(u128::from(u64::MAX)) as u64;
        let spawn = spawn_slot_gate.lock().await;
        let spawn_acquired = Instant::now();
        let spawn_wait_ms = spawn_acquired
            .duration_since(worktree_acquired)
            .as_millis()
            .min(u128::from(u64::MAX)) as u64;
        Self {
            _spawn: spawn,
            _worktree: worktree,
            action,
            worktree_wait_ms,
            spawn_wait_ms,
            worktree_acquired,
            spawn_acquired,
        }
    }
}

pub(crate) async fn stop_gates<'a>(
    worktree: &'a AsyncMutex<()>,
    spawn: &'a AsyncMutex<()>,
) -> SlotGates<'a> {
    SlotGates::acquire("stop_owned_slot", worktree, spawn).await
}

impl Drop for SlotGates<'_> {
    fn drop(&mut self) {
        let now = Instant::now();
        let worktree_gate_hold_ms = now
            .duration_since(self.worktree_acquired)
            .as_millis()
            .min(u128::from(u64::MAX)) as u64;
        let spawn_gate_hold_ms = now
            .duration_since(self.spawn_acquired)
            .as_millis()
            .min(u128::from(u64::MAX)) as u64;
        let active = ACTIVE_REOPEN.try_with(Clone::clone).ok();
        tracing::info!(
            target: "runtime_restart_trace",
            phase = "slot_gates",
            action = self.action,
            operation_digest = active.as_ref().map(|c| c.operation_digest.as_str()),
            slot_digest = active.as_ref().map(|c| c.slot_digest.as_str()),
            worktree_gate_wait_ms = self.worktree_wait_ms,
            worktree_gate_hold_ms,
            spawn_gate_wait_ms = self.spawn_wait_ms,
            spawn_gate_hold_ms,
            monotonic_us = monotonic_us(),
            "Runtime slot gate wait and hold completed"
        );
    }
}

pub(crate) fn acp_initialize_params() -> Value {
    json!({
        "protocolVersion": 1,
        "clientCapabilities": {
            "fs": { "readTextFile": false, "writeTextFile": false },
            "elicitation": { "url": {} },
            "_meta": {
                "jetbrains": { "air": { "version": 1, "capabilities": ["sessionFailure"] } }
            }
        }
    })
}

pub(crate) async fn timed_acp_call<T, E, F>(
    method: &'static str,
    mcp_server_count: usize,
    future: F,
) -> Result<T, E>
where
    F: Future<Output = Result<T, E>>,
{
    let phase = match method {
        "initialize" => "acp_initialize",
        "session/load" => "acp_session_load",
        "session/new" => "acp_session_new",
        _ => "acp_startup",
    };
    let started = Instant::now();
    let result = future.await;
    let elapsed = started.elapsed();
    let active = ACTIVE_REOPEN.try_with(Clone::clone).ok();
    tracing::info!(
        target: "runtime_restart_trace",
        phase,
        method,
        mcp_server_count,
        operation_digest = active.as_ref().map(|c| c.operation_digest.as_str()),
        slot_digest = active.as_ref().map(|c| c.slot_digest.as_str()),
        boot = active.as_ref().map(|c| c.boot.as_str()),
        runtime_generation = active.as_ref().map(|c| c.runtime_generation),
        write_fence = active.as_ref().map(|c| c.fence),
        originating_fence = active.as_ref().map(|c| c.originating_fence),
        elapsed_ms = elapsed.as_millis().min(u128::from(u64::MAX)) as u64,
        elapsed_us = elapsed.as_micros().min(u128::from(u64::MAX)) as u64,
        monotonic_us = monotonic_us(),
        outcome = if result.is_ok() { "ok" } else { "error" },
        "Runtime native ACP startup RPC completed"
    );
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn slot_gates_measure_wait_and_hold_in_canonical_lock_order() {
        let worktree = AsyncMutex::new(());
        let spawn = AsyncMutex::new(());
        let gates = SlotGates::acquire("test_reopen", &worktree, &spawn).await;
        assert!(worktree.try_lock().is_err());
        assert!(spawn.try_lock().is_err());
        drop(gates);
        assert!(worktree.try_lock().is_ok());
        assert!(spawn.try_lock().is_ok());
    }

    #[tokio::test]
    async fn ledger_decision_distinguishes_new_and_in_flight() {
        let (_, decision_new) = scope_ledger_decision(async {
            record_ledger_decision(false);
        })
        .await;
        assert_eq!(decision_new, Some("new"));
        let (_, decision_in_flight) = scope_ledger_decision(async {
            record_ledger_decision(true);
        })
        .await;
        assert_eq!(decision_in_flight, Some("in_flight"));
        let (_, decision_refused) = scope_ledger_decision(async {}).await;
        assert_eq!(decision_refused, None);
    }
}
