//! Scan Active Sandbox credential deliveries under current receiver custody.

use crate::credential_delivery_rules::{
    credential_delivery_count, credential_delivery_page_full, remember_credential_delivery_error,
    CredentialDeliveryError,
};
use layer2_core::agent_ownership::{ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer2_core::{sandbox_shard_id, SandboxId};
use tokio::sync::Mutex;

#[async_trait::async_trait]
pub trait CredentialDeliveryPort: Send + Sync {
    type Proof: Send;
    type Reservation<'a>: Send
    where
        Self: 'a;

    async fn due(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&SandboxId>,
        limit: u16,
    ) -> Result<Vec<(Sandbox, u64)>, SandboxStoreError>;

    fn placement_accepts(&self, candidate: &ScopedCandidate<SandboxId>) -> bool;
    fn reserve<'a>(&'a self, id: &'a SandboxId) -> Option<Self::Reservation<'a>>;

    async fn confirm(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        epoch: u64,
    ) -> Result<Option<Self::Proof>, SandboxStoreError>;

    async fn maintain(
        &self,
        candidate: &ScopedCandidate<SandboxId>,
        sandbox: &Sandbox,
        proof: Self::Proof,
        member: &str,
    ) -> Result<bool, SandboxStoreError>;
}

// formal: blocked — Use credential_delivery_page_full for the cursor. Await the original scoped confirmation and delivery, then apply credential_delivery_count and remember_credential_delivery_error | credential_delivery::credential_maintenance_requires_confirmation_and_a_second_placement_check
pub async fn run<P: CredentialDeliveryPort>(
    port: &P,
    cursor: &Mutex<Option<ScopedCursor<SandboxId>>>,
    scope: &WorkScope<'_>,
    limit: u16,
) -> Result<usize, SandboxStoreError> {
    let rows = {
        let mut cursor = cursor.lock().await;
        let after = cursor
            .as_ref()
            .filter(|cursor| scope.accepts_cursor(cursor));
        let rows = port
            .due(scope, after.map(|cursor| &cursor.after), limit)
            .await?;
        *cursor = if credential_delivery_page_full(rows.len(), limit) {
            rows.last().map(|(sandbox, _)| ScopedCursor {
                placement_revision: scope.placement_revision,
                after: sandbox.id.clone(),
            })
        } else {
            None
        };
        rows
    };
    let mut completed = 0;
    let mut first_error = None;
    for (sandbox, epoch) in rows {
        let candidate = ScopedCandidate {
            id: sandbox.id.clone(),
            sandbox_id: sandbox.id.clone(),
            shard_id: sandbox_shard_id(sandbox.id.as_str()),
            placement_revision: scope.placement_revision,
        };
        if !port.placement_accepts(&candidate) {
            break;
        }
        let Some(_slot) = port.reserve(&candidate.id) else {
            continue;
        };
        let result = async {
            let Some(proof) = port.confirm(scope, &sandbox, epoch).await? else {
                return Ok(false);
            };
            if !port.placement_accepts(&candidate) {
                return Ok(false);
            }
            port.maintain(&candidate, &sandbox, proof, scope.member_instance_id)
                .await
        }
        .await;
        match result {
            Ok(delivered) => completed += credential_delivery_count(delivered),
            Err(error) => record_error(&mut first_error, error),
        }
    }
    first_error.map_or(Ok(completed), Err)
}

// formal: core — Preserve the original store error when its tag and the current error slot select it | credential_delivery_rules::remember_credential_delivery_error
fn record_error(first_error: &mut Option<SandboxStoreError>, error: SandboxStoreError) {
    let kind = match error {
        SandboxStoreError::Conflict => CredentialDeliveryError::Conflict,
        _ => CredentialDeliveryError::Other,
    };
    if remember_credential_delivery_error(kind, first_error.is_some()) {
        *first_error = Some(error);
    }
}
