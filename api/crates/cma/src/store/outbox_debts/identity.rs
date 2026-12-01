//! Durable resource, operation, and mint identities for outbox rows.

use layer2_core::{
    sandbox_shard_id, AgentId, CompensationDebtKind, DerivedOpKey, DeterministicKeyTree, SandboxId,
    SubjectId, WorkspaceId,
};
use mongodb::bson::{doc, Document};
use serde::{Deserialize, Serialize};

use super::{signed, CredentialTarget, DebtRef, WriterError, CREDENTIAL};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DebtResource {
    Sandbox(SandboxId),
    Workspace(WorkspaceId),
    Agent(AgentId),
}

impl DebtResource {
    pub(super) fn id(&self) -> &str {
        match self {
            Self::Sandbox(id) => id.as_str(),
            Self::Workspace(id) => id.as_str(),
            Self::Agent(id) => id.as_str(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Origin {
    pub resource: DebtResource,
    pub sandbox_id: SandboxId,
    pub owner_id: SubjectId,
    pub op_id: String,
    /// Fence that admitted the operation and derived its immutable debt keys.
    pub op_fence: u64,
    /// Current custody fence used for aggregate checks after lease takeover.
    pub write_fence: u64,
}

impl Origin {
    pub fn key_tree(&self) -> DeterministicKeyTree {
        DeterministicKeyTree::new(self.resource.id(), self.op_id.as_str(), self.op_fence)
    }

    pub fn debt_key(&self, kind: CompensationDebtKind) -> String {
        self.key_tree().compensation_debt_key(kind)
    }

    pub fn shard_id(&self) -> u16 {
        sandbox_shard_id(self.sandbox_id.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GuardRef {
    pub origin: Origin,
    pub debt_key: String,
    pub mint_key: DerivedOpKey,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PreparedMintIdentity {
    pub provider_identity: String,
    pub request_digest: String,
}

impl DebtResource {
    fn kind(&self) -> &'static str {
        match self {
            Self::Sandbox(_) => "sandbox",
            Self::Workspace(_) => "workspace",
            Self::Agent(_) => "agent",
        }
    }
}

impl Origin {
    pub(super) fn validate(&self) -> Result<(), WriterError> {
        for value in [
            self.resource.id(),
            self.sandbox_id.as_str(),
            self.owner_id.as_str(),
            &self.op_id,
        ] {
            nonempty(value)?;
        }
        if matches!(&self.resource, DebtResource::Sandbox(id) if id != &self.sandbox_id)
            || self.op_fence == 0
            || self.write_fence < self.op_fence
        {
            return Err(WriterError::Invalid("origin lineage"));
        }
        signed(self.write_fence)?;
        Ok(())
    }

    pub(super) fn envelope(&self, kind: CompensationDebtKind) -> Result<Document, WriterError> {
        self.validate()?;
        let key = self.debt_key(kind);
        Ok(doc! {
            "_id": &key, "debt_key": &key, "kind": kind.as_str(),
            "resource_kind": self.resource.kind(), "resource_id": self.resource.id(),
            "sandbox_id": self.sandbox_id.as_str(), "owner_id": self.owner_id.as_str(),
            "op_id": &self.op_id, "op_fence": signed(self.op_fence)?,
            "shard_id": i32::from(self.shard_id()),
        })
    }

    pub(super) fn reference(&self, kind: CompensationDebtKind) -> DebtRef {
        DebtRef {
            key: self.debt_key(kind),
            kind,
            origin_fence: self.op_fence,
        }
    }

    pub(super) fn mint_guard_key<'a>(&self, payload: &'a Document) -> Option<&'a str> {
        if !matches!(self.resource, DebtResource::Sandbox(_)) || payload.len() != 1 {
            return None;
        }
        let key = payload.get_str("mint_op_id").ok()?;
        (key == self.key_tree().credential_issuance_key().as_str()).then_some(key)
    }
}

impl GuardRef {
    pub(super) fn envelope(&self) -> Result<Document, WriterError> {
        if !matches!(self.origin.resource, DebtResource::Sandbox(_))
            || self.debt_key != self.origin.debt_key(CREDENTIAL)
            || self.mint_key != self.origin.key_tree().credential_issuance_key()
        {
            return Err(WriterError::Invalid("mint guard identity"));
        }
        let mut envelope = self.origin.envelope(CREDENTIAL)?;
        envelope.insert("payload", doc! {"mint_op_id": self.mint_key.as_str()});
        Ok(envelope)
    }
}

impl PreparedMintIdentity {
    pub(super) fn validate(&self) -> Result<(), WriterError> {
        nonempty(&self.provider_identity)?;
        if !digest(&self.request_digest) {
            return Err(WriterError::Invalid("prepared mint digest"));
        }
        Ok(())
    }

    pub(super) fn target(&self, mint_op_id: &str) -> CredentialTarget {
        CredentialTarget::Mint {
            mint_op_id: mint_op_id.to_owned(),
            provider_identity: self.provider_identity.clone(),
            request_digest: self.request_digest.clone(),
        }
    }
}

pub(super) fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) fn nonempty(value: &str) -> Result<(), WriterError> {
    if value.trim().is_empty() || value.chars().any(char::is_control) {
        return Err(WriterError::Invalid("empty or malformed identity"));
    }
    Ok(())
}
