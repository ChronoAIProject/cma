//! Correlated per-phase tracing for scoped Agent Restart execution and rollback.
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::Agent;
use sha2::{Digest as _, Sha256};
use std::sync::OnceLock;
use std::time::Instant;

pub(super) fn monotonic_us() -> u64 {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    let origin = ORIGIN.get_or_init(Instant::now);
    origin.elapsed().as_micros().min(u128::from(u64::MAX)) as u64
}

pub(super) fn sha256_hex(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

pub(super) struct RestartTerminal {
    pub(super) outcome: &'static str,
    pub(super) reason: &'static str,
    pub(super) old_expiry_ms: i64,
    pub(super) new_expiry_ms: i64,
    pub(super) remaining_deadline_ms: i64,
    pub(super) cancelled: bool,
    pub(super) next_wake_ms: Option<u64>,
}

pub(super) struct RestartTrace {
    operation_hash: String,
    rt_op_hash: String,
    agent_hash: String,
    owner_epoch: Option<u64>,
    originating_fence: u64,
    write_fence: u64,
    runtime_generation: Option<u64>,
    next_incarnation: Option<u64>,
    boot_id: Option<String>,
    deadline_at_ms: i64,
    started: tokio::time::Instant,
}

impl RestartTrace {
    pub(super) fn new(
        agent: &Agent,
        lease: &ActiveOpLease,
        owner_epoch: Option<u64>,
        rt_op_action: &str,
    ) -> Self {
        let rt_op = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key(rt_op_action);
        Self {
            operation_hash: sha256_hex(&lease.op_id),
            rt_op_hash: sha256_hex(rt_op.as_str()),
            agent_hash: sha256_hex(agent.id.as_str()),
            owner_epoch,
            originating_fence: lease.originating_fence(),
            write_fence: lease.op_fence,
            runtime_generation: agent.conversation.runtime_generation,
            next_incarnation: agent
                .conversation
                .runtime_generation
                .and_then(|generation| generation.checked_add(1)),
            boot_id: None,
            deadline_at_ms: lease.deadline_at_ms,
            started: tokio::time::Instant::now(),
        }
    }

    pub(super) fn set_runtime(&mut self, generation: u64, boot_id: &str) {
        self.runtime_generation = Some(generation);
        self.boot_id = Some(boot_id.to_owned());
    }

    #[cfg(test)]
    pub(super) fn for_test(
        agent_id: &layer2_core::AgentId,
        lease: &ActiveOpLease,
        owner_epoch: Option<u64>,
    ) -> Self {
        let rt_op = lease
            .effect_keys(agent_id.as_str())
            .supervisor_operation_key("restart_agent");
        Self {
            operation_hash: sha256_hex(&lease.op_id),
            rt_op_hash: sha256_hex(rt_op.as_str()),
            agent_hash: sha256_hex(agent_id.as_str()),
            owner_epoch,
            originating_fence: lease.originating_fence(),
            write_fence: lease.op_fence,
            runtime_generation: Some(1),
            next_incarnation: Some(2),
            boot_id: Some("boot-test".to_owned()),
            deadline_at_ms: lease.deadline_at_ms,
            started: tokio::time::Instant::now(),
        }
    }

    pub(super) fn phase_ok(&self, phase: &'static str, elapsed_ms: u64) {
        self.phase_result(phase, elapsed_ms, "ok", None);
    }

    pub(super) fn phase_result(
        &self,
        phase: &'static str,
        elapsed_ms: u64,
        outcome: &'static str,
        reason: Option<&'static str>,
    ) {
        tracing::info!(
            target: "agent_restart_trace",
            operation_hash = %self.operation_hash,
            rt_op_hash = %self.rt_op_hash,
            agent_hash = %self.agent_hash,
            owner_epoch = self.owner_epoch,
            originating_fence = self.originating_fence,
            write_fence = self.write_fence,
            runtime_generation = self.runtime_generation,
            next_incarnation = self.next_incarnation,
            boot_id = self.boot_id.as_deref(),
            phase,
            elapsed_ms,
            monotonic_us = monotonic_us(),
            outcome,
            reason,
            "Agent Restart phase completed"
        );
    }

    pub(super) fn lease_renewed(
        &self,
        old_confirmed_expiry_ms: i64,
        new_confirmed_expiry_ms: i64,
        remaining_deadline_ms: i64,
    ) {
        tracing::info!(
            target: "agent_restart_trace",
            operation_hash = %self.operation_hash,
            rt_op_hash = %self.rt_op_hash,
            agent_hash = %self.agent_hash,
            owner_epoch = self.owner_epoch,
            originating_fence = self.originating_fence,
            write_fence = self.write_fence,
            runtime_generation = self.runtime_generation,
            next_incarnation = self.next_incarnation,
            boot_id = self.boot_id.as_deref(),
            phase = "lease_renewed",
            old_confirmed_expiry_ms,
            new_confirmed_expiry_ms,
            remaining_deadline_ms,
            deadline_at_ms = self.deadline_at_ms,
            elapsed_ms = self.total_elapsed_ms(),
            monotonic_us = monotonic_us(),
            outcome = "renewed",
            "Agent Restart custody lease renewed"
        );
    }

    pub(super) fn terminal(&self, summary: RestartTerminal) {
        let elapsed_ms = self.total_elapsed_ms();
        let monotonic_us = monotonic_us();
        if matches!(summary.outcome, "published" | "rolled_back") {
            tracing::info!(
                target: "agent_restart_trace",
                operation_hash = %self.operation_hash,
                rt_op_hash = %self.rt_op_hash,
                agent_hash = %self.agent_hash,
                owner_epoch = self.owner_epoch,
                originating_fence = self.originating_fence,
                write_fence = self.write_fence,
                runtime_generation = self.runtime_generation,
                next_incarnation = self.next_incarnation,
                boot_id = self.boot_id.as_deref(),
                phase = "attempt_end",
                old_confirmed_expiry_ms = summary.old_expiry_ms,
                new_confirmed_expiry_ms = summary.new_expiry_ms,
                remaining_deadline_ms = summary.remaining_deadline_ms,
                elapsed_ms,
                monotonic_us,
                outcome = summary.outcome,
                reason = summary.reason,
                cancelled = summary.cancelled,
                next_wake_ms = summary.next_wake_ms,
                "Agent Restart attempt finished"
            );
        } else {
            tracing::warn!(
                target: "agent_restart_trace",
                operation_hash = %self.operation_hash,
                rt_op_hash = %self.rt_op_hash,
                agent_hash = %self.agent_hash,
                owner_epoch = self.owner_epoch,
                originating_fence = self.originating_fence,
                write_fence = self.write_fence,
                runtime_generation = self.runtime_generation,
                next_incarnation = self.next_incarnation,
                boot_id = self.boot_id.as_deref(),
                phase = "attempt_end",
                old_confirmed_expiry_ms = summary.old_expiry_ms,
                new_confirmed_expiry_ms = summary.new_expiry_ms,
                remaining_deadline_ms = summary.remaining_deadline_ms,
                elapsed_ms,
                monotonic_us,
                outcome = summary.outcome,
                reason = summary.reason,
                cancelled = summary.cancelled,
                next_wake_ms = summary.next_wake_ms,
                "Agent Restart attempt did not publish"
            );
        }
    }

    fn total_elapsed_ms(&self) -> u64 {
        self.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
    }
}

pub(super) fn elapsed_ms(started: tokio::time::Instant) -> u64 {
    started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}
