//! Durable resource, operation, and mint identities for outbox rows.

use cma_core_store::outbox_settlement_rules::{outbox_mint_guard_key, SettlementResource};
use layer2_core::{
    sandbox_shard_id, AgentId, CompensationDebtKind, DerivedOpKey, DeterministicKeyTree, SandboxId,
    SubjectId, WorkspaceId,
};
use layer3_adapter::agent_sandbox::NativePoolClaim;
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

    // formal: no decision — Carry each resource's original type and ID into the settlement rule.
    pub(super) fn settlement_resource(&self) -> SettlementResource<'_> {
        match self {
            Self::Sandbox(id) => SettlementResource::Sandbox(id.as_str()),
            Self::Workspace(id) => SettlementResource::Workspace(id.as_str()),
            Self::Agent(id) => SettlementResource::Agent(id.as_str()),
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

    // formal: no decision — Pass the original BSON lookup result, payload length, resource and issuing key to cma_core_store::outbox_settlement_rules::outbox_mint_guard_key.
    pub(super) fn mint_guard_key<'a>(&self, payload: &'a Document) -> Option<&'a str> {
        outbox_mint_guard_key(
            self.resource.settlement_resource(),
            payload.len(),
            payload.get_str("mint_op_id"),
            self.key_tree().credential_issuance_key().as_str(),
        )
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
    owner_id: &str,
) -> Result<(), WriterError> {
    let home = optional_document(payload, "legacy_home")?;
    let runtime = optional_document(payload, "legacy_runtime")?;
    let reservation = optional_document(payload, "legacy_runtime_provision")?;
    if home.is_none() && runtime.is_none() && reservation.is_none() {
        return Err(WriterError::Invalid("missing historical home allocation"));
    }

    for allocation in [Some(payload), home, runtime, reservation]
        .into_iter()
        .flatten()
    {
        validate_recorded_scope(allocation, sandbox_id, owner_id)?;
    }
    let storage_reference = home
        .map(|home| migrated_home_reference(home, sandbox_id, owner_id, runtime))
        .transpose()?
        .flatten();
    if payload.contains_key("home_pvc") && Some(string(payload, "home_pvc")?) != storage_reference {
        return Err(WriterError::Invalid("historical home reference"));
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

const REPEATED_HOME_IDENTITIES: &[&str] = &[
    "volume_id",
    "storage_reference",
    "storage_generation",
    "scope",
    "request_sha256",
];

fn validate_recorded_scope(
    row: &Document,
    sandbox_id: &str,
    owner_id: &str,
) -> Result<(), WriterError> {
    for (field, expected) in [
        ("sandbox_id", sandbox_id),
        ("owner", owner_id),
        ("owner_id", owner_id),
    ] {
        if row.contains_key(field) && string(row, field)? != expected {
            return Err(WriterError::Invalid("historical home allocation scope"));
        }
    }
    Ok(())
}

fn migrated_home_reference<'a>(
    home: &'a Document,
    sandbox_id: &str,
    owner_id: &str,
    runtime: Option<&Document>,
) -> Result<Option<&'a str>, WriterError> {
    let request = home
        .get_document("request")
        .map_err(|_| WriterError::Invalid("historical home request"))?;
    string(request, "sandbox_id")?;
    string(request, "volume_id")?;
    validate_recorded_scope(request, sandbox_id, owner_id)?;

    let receipt = historical_optional_document(home, "receipt")?;
    if let Some(receipt) = receipt {
        validate_recorded_scope(receipt, sandbox_id, owner_id)?;
    }
    let records = [Some(home), Some(request), receipt];
    for field in REPEATED_HOME_IDENTITIES {
        let mut observed = None;
        for record in records.into_iter().flatten().filter(|record| {
            record.contains_key(field)
                && !(*field == "scope" && record.get(field) == Some(&Bson::Null))
        }) {
            let value = string(record, field)?;
            if observed
                .replace(value)
                .is_some_and(|previous| previous != value)
            {
                return Err(WriterError::Invalid(
                    "historical home request and receipt identity",
                ));
            }
        }
    }

    let storage = receipt
        .map(|receipt| string(receipt, "storage_reference"))
        .transpose()?;
    let native_pool = historical_optional_document(home, "native_pool")?;
    let native_authority = receipt
        .map(|receipt| historical_optional_document(receipt, "native_authority"))
        .transpose()?
        .flatten();
    let full_receipt = receipt.is_some_and(|receipt| {
        ["volume_id", "storage_generation", "request_sha256"]
            .iter()
            .any(|field| receipt.contains_key(field))
    });
    // Reference-only receipts predate the full request digest and native custody.
    if records
        .into_iter()
        .flatten()
        .any(|record| record.contains_key("request_sha256"))
        || full_receipt
        || native_pool.is_some()
        || native_authority.is_some()
    {
        let request: layer3_adapter::HomeVolumeRequest = decode_home_request(request)?;
        request
            .validate()
            .map_err(|_| WriterError::Invalid("historical home request"))?;
        let digest = request.computed_sha256();
        for record in records
            .into_iter()
            .flatten()
            .filter(|record| record.contains_key("request_sha256"))
        {
            if string(record, "request_sha256")? != digest {
                return Err(WriterError::Invalid("historical home receipt digest"));
            }
        }
        validate_native_home_identity(&request, native_pool, receipt, storage, runtime)?;
    }
    Ok(storage)
}

fn historical_optional_document<'a>(
    row: &'a Document,
    field: &str,
) -> Result<Option<&'a Document>, WriterError> {
    if row.get(field) == Some(&Bson::Null) {
        return Ok(None);
    }
    optional_document(row, field)
}

fn decode_home_request(
    record: &Document,
) -> Result<layer3_adapter::HomeVolumeRequest, WriterError> {
    // These duplicated fields are checked against custody before decoding the
    // canonical adapter request used to compute its digest.
    let mut request = record.clone();
    for field in [
        "owner",
        "owner_id",
        "storage_reference",
        "storage_generation",
        "request_sha256",
    ] {
        request.remove(field);
    }
    super::decode(&request)
}

fn validate_native_home_identity(
    request: &layer3_adapter::HomeVolumeRequest,
    pool: Option<&Document>,
    receipt: Option<&Document>,
    storage: Option<&str>,
    runtime: Option<&Document>,
) -> Result<(), WriterError> {
    let invalid = || WriterError::Invalid("historical native home authority");
    let pool = pool
        .map(super::decode::<layer2_core::sandbox::SandboxNativePool>)
        .transpose()?;
    if let Some(pool) = &pool {
        pool.validate_for(request).map_err(|_| invalid())?;
        let cleanup = pool.cleanup.as_ref();
        let cleanup_claim = cleanup.and_then(|cleanup| cleanup.claim.as_ref());
        if &pool.request.home != request
            || pool.request.pool.spec.home != request.policy
            || pool.request.runtime_generation == 0
            || cleanup.is_some_and(|cleanup| cleanup.request != pool.request)
            || [pool.claim.as_ref(), cleanup_claim]
                .into_iter()
                .flatten()
                .any(|claim| claim.request != pool.request || !valid_native_claim_identity(claim))
            || pool
                .claim
                .as_ref()
                .zip(cleanup_claim)
                .is_some_and(|(claim, cleanup)| !same_recorded_claim(claim, cleanup))
        {
            return Err(invalid());
        }
        if let Some((storage, name)) = storage.zip(
            pool.claim
                .as_ref()
                .or(cleanup_claim)
                .and_then(|claim| claim.sandbox_name.as_deref()),
        ) {
            if storage != format!("home-{name}") {
                return Err(invalid());
            }
        }
    }
    let Some(receipt) = receipt else {
        return Ok(());
    };
    if !request.policy.is_native_vct()
        && !["volume_id", "storage_generation", "request_sha256"]
            .iter()
            .any(|field| receipt.contains_key(field))
        && historical_optional_document(receipt, "native_authority")?.is_none()
    {
        return Ok(());
    }
    let mut receipt = receipt.clone();
    for field in ["sandbox_id", "owner", "owner_id", "scope"] {
        receipt.remove(field);
    }
    let receipt: layer3_adapter::HomeVolumeReceipt = super::decode(&receipt)?;
    receipt.validate_for(request).map_err(|_| invalid())?;
    if receipt
        .native_authority
        .as_ref()
        .is_some_and(|origin| !valid_native_home_origin(origin))
    {
        return Err(invalid());
    }
    if let (Some(pool), Some(origin)) = (&pool, &receipt.native_authority) {
        let cleanup = pool.cleanup.as_ref();
        let claims = [
            pool.claim.as_ref(),
            cleanup.and_then(|cleanup| cleanup.claim.as_ref()),
        ];
        if origin.claim.request != pool.request
            || claims
                .into_iter()
                .flatten()
                .any(|claim| !same_recorded_claim(claim, &origin.claim))
        {
            return Err(invalid());
        }
        if let Some(cleanup) = cleanup {
            if cleanup.members.iter().any(|member| {
                Some(&member.name) == origin.claim.sandbox_name.as_ref()
                    && (member.uid != origin.sandbox_uid
                        || member
                            .pvc_uid
                            .as_ref()
                            .is_some_and(|uid| *uid != origin.pvc_uid))
            }) {
                return Err(invalid());
            }
        }
    }
    if let Some((native, runtime)) = receipt.native_authority.as_ref().zip(runtime) {
        let runtime_id = string(runtime, "runtime_id")?;
        let same_member = if let Some(identity) = runtime_id.strip_prefix("agent-sandbox:") {
            let (name, uid) = identity
                .split_once(':')
                .filter(|(name, uid)| valid_native_label(name) && valid_native_label(uid))
                .ok_or_else(invalid)?;
            native.claim.sandbox_name.as_deref() == Some(name) && uid == native.sandbox_uid
        } else {
            // Historical name-only bindings cannot distinguish a reused name.
            native.claim.sandbox_name.as_deref() == Some(runtime_id)
        };
        if same_member
            && runtime.contains_key("provision_generation")
            && integer(runtime, "provision_generation")?
                != signed(native.claim.request.runtime_generation)?
        {
            return Err(invalid());
        }
    }
    Ok(())
}

pub(super) fn valid_native_claim_identity(claim: &NativePoolClaim) -> bool {
    valid_native_label(&claim.name)
        && valid_native_label(&claim.uid)
        && nonempty(&claim.resource_version).is_ok()
        && claim.sandbox_name.as_deref().is_none_or(valid_native_label)
}

pub(super) fn valid_native_home_origin(
    origin: &layer3_adapter::agent_sandbox::NativePoolHomeOrigin,
) -> bool {
    valid_native_claim_identity(&origin.claim)
        && origin.claim.request.validate().is_ok()
        && valid_native_label(&origin.sandbox_uid)
        && valid_native_label(&origin.pvc_uid)
}

fn valid_native_label(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() <= 63
        && bytes.first().is_some_and(u8::is_ascii_alphanumeric)
        && bytes.last().is_some_and(u8::is_ascii_alphanumeric)
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

fn same_recorded_claim(left: &NativePoolClaim, right: &NativePoolClaim) -> bool {
    left.name == right.name
        && left.uid == right.uid
        && left
            .sandbox_name
            .as_ref()
            .zip(right.sandbox_name.as_ref())
            .is_none_or(|(left, right)| left == right)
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

#[cfg(test)]
mod mint_guard_tests {
    use super::*;

    #[test]
    fn mint_guard_refuses_wrong_type_and_wrong_key_in_one_field_payloads() {
        let sandbox_id = SandboxId("sandbox-fixture".into());
        let origin = Origin {
            resource: DebtResource::Sandbox(sandbox_id.clone()),
            sandbox_id,
            owner_id: SubjectId("owner-fixture".into()),
            op_id: "retire-fixture".into(),
            op_fence: 3,
            write_fence: 5,
        };
        let issued = origin.key_tree().credential_issuance_key();
        let exact = doc! {"mint_op_id": issued.as_str()};
        assert_eq!(origin.mint_guard_key(&exact), Some(issued.as_str()));
        assert_eq!(origin.mint_guard_key(&doc! {"mint_op_id": 3}), None);
        assert_eq!(
            origin.mint_guard_key(&doc! {"mint_op_id": "different-key"}),
            None
        );
        assert_eq!(
            origin.mint_guard_key(&doc! {"irrelevant": issued.as_str()}),
            None
        );
    }
}
