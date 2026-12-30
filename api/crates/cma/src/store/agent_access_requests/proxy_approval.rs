//! Additional scope and consent checks for service access.
use super::*;
use crate::store::sandbox_credentials::approval::{check_origin, OriginCheck};
use layer2_core::sandbox::{agent_access::ApprovingKey, Sandbox};
use sha2::{Digest, Sha256};
use std::time::SystemTime;

#[derive(Clone, Copy)]
pub(crate) enum Approver<'a> {
    Owner,
    SignedPerson(SystemTime),
    AgentKey(&'a ApprovingKey),
}

impl<'a> Approver<'a> {
    pub(crate) fn key(self) -> Option<&'a ApprovingKey> {
        match self {
            Self::AgentKey(key) => Some(key),
            _ => None,
        }
    }

    pub(super) fn check_time(self) -> Result<(), AgentAccessError> {
        let expiry = match self {
            Self::Owner => None,
            Self::SignedPerson(expiry) => Some(expiry),
            Self::AgentKey(key) => key.expires_at,
        };
        if expiry.is_some_and(|end| end <= SystemTime::now()) {
            return Err(AgentAccessError::Forbidden);
        }
        Ok(())
    }

    pub(super) fn log(self, request_id: &str) {
        let (approver, key_id_sha256) = match self {
            Self::Owner => ("owner", None),
            Self::SignedPerson(_) => ("signed_person", None),
            Self::AgentKey(key) => (
                "agent_key",
                Some(format!("{:x}", Sha256::digest(key.key_id.as_bytes()))),
            ),
        };
        tracing::info!(
            parent: None,
            event = "agent_access_approved",
            request_id,
            approver,
            key_id_sha256,
            "Agent access approved"
        );
    }
}

pub(super) fn plain_approval(connection: bool, scope: &[ServiceId]) -> bool {
    !connection
        && !scope
            .iter()
            .any(|s| s.as_str() == crate::trigger::GITHUB_SERVICE)
}

/// The key may decide only what the Agent asked for. The transaction refuses
/// a list that leaves out a service as invalid input, for every approver.
pub(super) fn within_scope(
    services: &[ServiceId],
    baseline: &[ServiceId],
    current: &[ServiceId],
    requested: &[String],
) -> bool {
    let expected = baseline
        .iter()
        .chain(current)
        .map(|s| s.as_str())
        .chain(requested.iter().map(String::as_str))
        .collect::<std::collections::BTreeSet<_>>();
    services.iter().all(|s| expected.contains(s.as_str()))
}

async fn require_outside_key(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    proof: &ApprovingKey,
    session: &mut ClientSession,
) -> TxResult<()> {
    match check_origin(
        store,
        sandbox,
        &proof.key_id,
        Some(&proof.key_sha256),
        session,
    )
    .await?
    {
        OriginCheck::Allowed => Ok(()),
        OriginCheck::Refused => Err(AgentAccessError::Forbidden.into()),
        OriginCheck::InvalidRecord => Err(AgentAccessError::Unavailable.into()),
    }
}

pub(super) async fn check_key(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    proof: &ApprovingKey,
    scope: &[ServiceId],
    baseline: &[ServiceId],
    requested: &[String],
    session: &mut ClientSession,
) -> TxResult<()> {
    if sandbox.credential.selected_connection().is_some()
        || !within_scope(
            scope,
            baseline,
            &sandbox.credential.effective_reaches(),
            requested,
        )
    {
        return Err(AgentAccessError::Forbidden.into());
    }
    require_outside_key(store, sandbox, proof, session).await
}

impl ApprovalCatalog {
    pub(crate) fn requested(&self) -> &[String] {
        match self {
            Self::Replay(record) => &record.proposal.services,
            Self::Pending(_, services) => services,
        }
    }

    /// The later provider check cannot tell an omitted service from a refusal.
    pub(crate) fn requires_listed(&self, services: &[String]) -> Result<(), AgentAccessError> {
        if self.requested().iter().all(|id| services.contains(id)) {
            Ok(())
        } else {
            Err(AgentAccessError::Invalid)
        }
    }
}

impl ApprovalSelection<'_> {
    pub(super) async fn check_replay(
        &self,
        store: &MongoSandboxStore,
        record: &AgentAccessRecord,
        session: &mut ClientSession,
    ) -> TxResult<()> {
        if let Approver::AgentKey(proof) = self.approver {
            let snapshot =
                validate_lineage_transaction(store, &record.requester, session, false).await?;
            // The stored services already match the retry. Later grants can widen the Sandbox.
            require_outside_key(store, &snapshot.resource.lineage.sandbox, proof, session).await?;
        }
        Ok(())
    }
}
