//! The Sandbox is the credential boundary, including every sibling Agent.
use super::*;
use crate::store::sandbox_credentials::{
    self as custody, SANDBOX_CREDENTIALS, SANDBOX_CREDENTIAL_REVOCATIONS,
};
use layer2_core::sandbox::agent_access::ApprovingKey;
use layer2_core::sandbox::{Sandbox, SandboxCredentialSource};
use mongodb::bson::Document;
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

pub(crate) fn allows_agent_approve_own_sandbox<'a>(
    key: &str,
    hash: &str,
    held: impl IntoIterator<Item = &'a str>,
    unresolved: bool,
) -> bool {
    let own = held
        .into_iter()
        .any(|id| id == key || id.strip_prefix("provided-") == Some(hash));
    !unresolved && !own
}

pub(super) fn plain_approval(connection: bool, scope: &[ServiceId]) -> bool {
    !connection
        && !scope
            .iter()
            .any(|s| s.as_str() == crate::trigger::GITHUB_SERVICE)
}

pub(super) fn exact_scope(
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
    services.iter().map(|s| s.as_str()).eq(expected)
}

pub(in crate::store) async fn check_origin(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    proof: &ApprovingKey,
    session: &mut ClientSession,
) -> TxResult<()> {
    let database = store.client.database(&store.sandboxes.namespace().db);
    let target = sandbox.id.as_str();
    let intent = database
        .collection::<Document>(custody::issuance::COLLECTION)
        .find_one(doc! {"_id":target})
        .session(&mut *session)
        .await?
        .map(custody::decode_issuance_record)
        .transpose()
        .map_err(|_| AgentAccessError::Unavailable)?;
    let unresolved = match intent {
        Some(row) => {
            row.owner != sandbox.owner
                || row.sandbox_id != sandbox.id
                || row.state == crate::sandbox::IssuanceState::Unknown
        }
        None => store
            .sandboxes
            .find_one(doc! {"_id":target,"credential_issuance_fence":{"$exists":true,"$ne":0}})
            .projection(doc! {"_id":1})
            .session(&mut *session)
            .await?
            .is_some(),
    };
    let credential = &sandbox.credential;
    let mut held: Vec<_> = credential
        .current
        .iter()
        .chain(&credential.pending)
        .map(|v| v.provider_key_id.clone())
        .chain(
            credential
                .revoke_debt
                .iter()
                .map(|v| v.provider_key_id.clone()),
        )
        .collect();
    if let SandboxCredentialSource::Provided { key_sha256 } = &credential.source {
        held.push(format!("provided-{key_sha256}"));
    }
    // Include durably accepted material awaiting publication and detached revocation work.
    let supplied = format!("provided-{}", proof.key_sha256);
    for name in [SANDBOX_CREDENTIALS, SANDBOX_CREDENTIAL_REVOCATIONS] {
        if let Some(row) = database
            .collection::<Document>(name)
            .find_one(
                doc! {"sandbox_id":target,"provider_key_id":{"$in":[&proof.key_id,&supplied]}},
            )
            .projection(doc! {"provider_key_id":1})
            .session(&mut *session)
            .await?
        {
            held.push(
                row.get_str("provider_key_id")
                    .map_err(|_| AgentAccessError::Unavailable)?
                    .to_owned(),
            );
        }
    }
    if !allows_agent_approve_own_sandbox(
        &proof.key_id,
        &proof.key_sha256,
        held.iter().map(String::as_str),
        unresolved,
    ) {
        return Err(AgentAccessError::Forbidden.into());
    }
    Ok(())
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
        || !exact_scope(
            scope,
            baseline,
            &sandbox.credential.effective_reaches(),
            requested,
        )
    {
        return Err(AgentAccessError::Forbidden.into());
    }
    check_origin(store, sandbox, proof, session).await
}

impl ApprovalCatalog {
    pub(crate) fn requested(&self) -> &[String] {
        match self {
            Self::Replay(record) => &record.proposal.services,
            Self::Pending(_, services) => services,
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
            check_origin(store, &snapshot.resource.lineage.sandbox, proof, session).await?;
        }
        Ok(())
    }
}
