//! Lend the log handles and settings of the application's store to the shared log code.
use super::{hash_raw, MongoSandboxStore};
use crate::store::{agent_log_segments::StoreLogs, agent_log_telemetry::counters};
use std::marker::PhantomData;

impl MongoSandboxStore {
    // formal: no decision — Lend the handles, the settings and this store itself.
    pub(in crate::store) fn logs(&self) -> StoreLogs<'_> {
        StoreLogs {
            application: self,
            client: &self.client,
            agents: &self.agents,
            agent_log: &self.agent_log,
            segments: &self.segment_logs,
            source_key_index: &self.source_keys_index_verified,
            active_log_proofs: self.active_log_proofs,
            cooperation: self.scan_cooperation,
            counters,
            hash_head: hash_raw,
            bounded: Self::bounded_log_enabled,
            reads: PhantomData,
        }
    }
}
