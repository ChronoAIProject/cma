//! Correlated Restart receiver-grant and HTTP exchange spans for Layer 3 transport.
use std::future::Future;
use std::sync::OnceLock;
use std::time::Instant;

use crate::hosted::HostedMutation;
use crate::wire::v4::MutationProvenance;
use sha2::{Digest as _, Sha256};

fn monotonic_us() -> u64 {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    let origin = ORIGIN.get_or_init(Instant::now);
    origin.elapsed().as_micros().min(u128::from(u64::MAX)) as u64
}

fn sha256_hex(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

pub(super) struct MutationTrace<'a> {
    mutation: &'a HostedMutation,
    provenance: &'a MutationProvenance,
    owner_epoch: Option<u64>,
}

impl<'a> MutationTrace<'a> {
    pub(super) fn new(
        mutation: &'a HostedMutation,
        provenance: &'a MutationProvenance,
        owner_epoch: Option<u64>,
    ) -> Self {
        Self {
            mutation,
            provenance,
            owner_epoch,
        }
    }

    pub(super) async fn grant<T, E>(
        &self,
        future: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        let started = Instant::now();
        let result = future.await;
        if let HostedMutation::Restart(request) = self.mutation {
            tracing::info!(
                target: "agent_restart_trace",
                phase = "receiver_grant",
                rt_op_hash = %sha256_hex(&request.request.rt_op_id),
                agent_hash = %sha256_hex(request.request.agent.agent_id.as_str()),
                owner_epoch = self.owner_epoch,
                originating_fence = self.provenance.originating_fence,
                write_fence = request.authority_fence,
                runtime_generation = self.provenance.runtime.generation,
                boot_id = %self.provenance.runtime.boot_id,
                elapsed_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
                monotonic_us = monotonic_us(),
                outcome = if result.is_ok() { "ok" } else { "error" },
                "Agent Restart receiver challenge/grant completed"
            );
        }
        result
    }

    pub(super) async fn http<E>(
        &self,
        future: impl Future<Output = Result<(http::StatusCode, Vec<u8>), E>>,
    ) -> Result<(http::StatusCode, Vec<u8>), E> {
        let started = Instant::now();
        let result = future.await;
        if let HostedMutation::Restart(request) = self.mutation {
            let http_status = result.as_ref().ok().map(|(status, _)| status.as_u16());
            tracing::info!(
                target: "agent_restart_trace",
                phase = "restart_http_exchange",
                rt_op_hash = %sha256_hex(&request.request.rt_op_id),
                agent_hash = %sha256_hex(request.request.agent.agent_id.as_str()),
                owner_epoch = self.owner_epoch,
                originating_fence = self.provenance.originating_fence,
                write_fence = request.authority_fence,
                runtime_generation = self.provenance.runtime.generation,
                boot_id = %self.provenance.runtime.boot_id,
                http_status,
                elapsed_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
                monotonic_us = monotonic_us(),
                outcome = if result.is_ok() { "ok" } else { "error" },
                "Agent Restart HTTP mutation exchange completed"
            );
        }
        result
    }
}
