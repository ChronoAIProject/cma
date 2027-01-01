//! Supply the application lock hints and actual turn tags to Usage.

use cma_usage::platform_write_coordination::PlatformWriteState;
use cma_usage::platform_write_rules::{PlatformTurnLog, PlatformWriteRequest};
use layer2_core::sandbox::{store::AgentConversationMutation, AgentLogKind};
use tokio::sync::MutexGuard;

use super::sandbox_mongo::MongoSandboxStore;

pub(super) type PlatformState = PlatformWriteState<super::budget::PlatformStopCache>;

impl MongoSandboxStore {
    // formal: no decision — Store the supplied counter layout on the application store.
    pub(crate) fn with_platform_counter_shards(mut self, enabled: bool) -> Self {
        self.platform_counter_shards = enabled;
        self
    }

    /// Admissions still share the settings fence in either accounting layout.
    // formal: blocked — Tokio Mutex waits after Usage's platform_write_queues admission and the actual settings hint. | distributed_counters_remove_routine_period_writes_and_retain_exact_totals
    pub(super) async fn platform_write_guard(&self) -> Option<MutexGuard<'_, ()>> {
        self.platform
            .writes
            .lock_for(
                PlatformWriteRequest::Admission,
                self.platform_counter_shards,
                || self.platform_enabled_hint(),
            )
            .await
    }

    // formal: blocked — Tokio Mutex applies the proved platform_write_queues disposition to the running counter layout. | distributed_counters_remove_routine_period_writes_and_retain_exact_totals
    pub(super) async fn platform_settlement_guard(&self) -> Option<MutexGuard<'_, ()>> {
        self.platform
            .writes
            .lock_for(
                PlatformWriteRequest::Settlement,
                self.platform_counter_shards,
                || self.platform_enabled_hint(),
            )
            .await
    }

    // formal: blocked — Project the canonical Layer 2 log tags before the proved platform_turn_queues and Tokio Mutex. | distributed_counters_remove_routine_period_writes_and_retain_exact_totals
    pub(super) async fn conversation_platform_guard(
        &self,
        mutation: &AgentConversationMutation,
    ) -> Option<MutexGuard<'_, ()>> {
        let logs: Vec<_> = mutation
            .agent_logs
            .iter()
            .map(|log| match log {
                AgentLogKind::TurnStarted { .. } => PlatformTurnLog::Started,
                AgentLogKind::TurnCompleted { .. }
                | AgentLogKind::TurnFailed { .. }
                | AgentLogKind::TurnInterrupted { .. } => PlatformTurnLog::Terminal,
                _ => PlatformTurnLog::Other,
            })
            .collect();
        self.platform
            .writes
            .lock_for(
                PlatformWriteRequest::Conversation(&logs),
                self.platform_counter_shards,
                || self.platform_enabled_hint(),
            )
            .await
    }
}
