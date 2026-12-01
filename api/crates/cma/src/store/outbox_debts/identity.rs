//! Durable resource, operation, and mint identities for outbox rows.

use layer2_core::{
    sandbox_shard_id, AgentId, CompensationDebtKind, DerivedOpKey, DeterministicKeyTree, SandboxId,
    SubjectId, WorkspaceId,
};
use mongodb::bson::{doc, Bson, Document};
use serde::{Deserialize, Serialize};

use super::{
    integer, optional_document, signed, string, CredentialTarget, DebtRef, WriterError, CREDENTIAL,
};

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

/// U4 can retain the runtime allocation even when no home request was recorded.
pub(super) fn validate_migrated_home(
    payload: &Document,
    sandbox_id: &str,
) -> Result<(), WriterError> {
    let home = optional_document(payload, "legacy_home")?;
    let runtime = optional_document(payload, "legacy_runtime")?;
    let reservation = optional_document(payload, "legacy_runtime_provision")?;
    if home.is_none() && runtime.is_none() && reservation.is_none() {
        return Err(WriterError::Invalid("missing historical home allocation"));
    }

    let mut storage_reference = None;
    if let Some(home) = home {
        let request = home
            .get_document("request")
            .map_err(|_| WriterError::Invalid("historical home request"))?;
        if string(request, "sandbox_id")? != sandbox_id {
            return Err(WriterError::Invalid("historical home Sandbox"));
        }
        string(request, "volume_id")?;
        if !matches!(home.get("receipt"), Some(Bson::Null)) {
            storage_reference = optional_document(home, "receipt")?
                .map(|receipt| migrated_home_reference(request, receipt))
                .transpose()?;
        }
    }
    if payload.contains_key("home_pvc") && Some(string(payload, "home_pvc")?) != storage_reference {
        return Err(WriterError::Invalid("historical home reference"));
    }
    for allocation in [runtime, reservation].into_iter().flatten() {
        if allocation.contains_key("sandbox_id") && string(allocation, "sandbox_id")? != sandbox_id
        {
            return Err(WriterError::Invalid("historical allocation Sandbox"));
        }
    }
    if let Some(runtime) = runtime {
        string(runtime, "runtime_id")?;
    }
    if let Some(reservation) = reservation {
        string(reservation, "operation_id")?;
        if integer(reservation, "generation")? <= 0 {
            return Err(WriterError::Invalid("historical allocation generation"));
        }
    }
    Ok(())
}

fn migrated_home_reference<'a>(
    request: &Document,
    receipt: &'a Document,
) -> Result<&'a str, WriterError> {
    for field in ["volume_id", "sandbox_id"] {
        if receipt.contains_key(field) && string(receipt, field)? != string(request, field)? {
            return Err(WriterError::Invalid("historical home receipt identity"));
        }
    }
    if receipt.contains_key("storage_generation") {
        string(receipt, "storage_generation")?;
    }
    // Some historical receipts retain only the storage reference. Compare the
    // digest and native authority when the receipt records them.
    let has_digest = receipt.contains_key("request_sha256");
    let has_native_authority = receipt
        .get("native_authority")
        .is_some_and(|value| *value != Bson::Null);
    if has_digest || has_native_authority {
        let request: layer3_adapter::HomeVolumeRequest = super::decode(request)?;
        request
            .validate()
            .map_err(|_| WriterError::Invalid("historical home request"))?;
        if has_digest && string(receipt, "request_sha256")? != request.computed_sha256() {
            return Err(WriterError::Invalid("historical home receipt digest"));
        }
        if has_native_authority {
            let authority: layer3_adapter::HomeVolumeReceipt = super::decode(receipt)?;
            authority
                .validate_for(&request)
                .map_err(|_| WriterError::Invalid("historical native home authority"))?;
        }
    }
    string(receipt, "storage_reference")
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
