//! Durable resource, operation, and mint identities for outbox rows.

use crate::{
    home_retirement_rules::{
        explicit_historical_home_reference_matches, historical_home_generation_target,
        historical_home_identity, historical_home_members_agree, historical_storage_member,
        historical_storage_reference_matches, native_home_attachment_coordinates,
        native_home_claim_coordinates, recorded_claims_agree,
    },
    outbox_record_rules::{
        historical_field_recorded, historical_generation, historical_home_is_complete,
        historical_home_recorded, historical_pool_identity, historical_receipt_claims,
        identities_valid, mint_guard_identity, mint_guard_payload, native_origin_is_valid,
        not_refused, recorded_in_any, reference_only_receipt, repeated_identity, same_generation,
        HistoricalPool, RecordedText, RepeatedIdentity,
    },
    outbox_settlement_rules::debt_origin_lineage,
    outbox_shared_values::{
        debt_resource_text, outbox_origin_debt_key, outbox_origin_key_tree, outbox_origin_shard,
    },
};
use bson::{doc, Bson, Document};
use cma_types::{CompensationDebtKind, DeterministicKeyTree};
use layer3_adapter::{
    agent_sandbox::{native_member_identity, NativePoolClaim},
    RuntimeHandle,
};

use super::{
    integer, optional_document, signed, string, CredentialTarget, DebtRef, GuardRef, Origin,
    PreparedMintIdentity, WriterError, CREDENTIAL,
};

pub trait DebtOriginExt {
    fn key_tree(&self) -> DeterministicKeyTree;
    fn debt_key(&self, kind: CompensationDebtKind) -> String;
    fn shard_id(&self) -> u16;
}

impl DebtOriginExt for Origin {
    // formal: no decision — Reuse the original Ops key tree for the unchanged shared value.
    fn key_tree(&self) -> DeterministicKeyTree {
        outbox_origin_key_tree(self)
    }

    // formal: no decision — Reuse the original Ops debt key for the unchanged shared value.
    fn debt_key(&self, kind: CompensationDebtKind) -> String {
        outbox_origin_debt_key(self, kind)
    }

    // formal: no decision — Reuse the original Sandbox shard calculation.
    fn shard_id(&self) -> u16 {
        outbox_origin_shard(self)
    }
}

pub trait DebtOriginStorageExt {
    fn validate(&self) -> Result<(), WriterError>;
    fn envelope(&self, kind: CompensationDebtKind) -> Result<Document, WriterError>;
    fn reference(&self, kind: CompensationDebtKind) -> DebtRef;
    fn mint_guard_key<'a>(&self, payload: &'a Document) -> Option<&'a str>;
}

impl DebtOriginStorageExt for Origin {
    // formal: core — Name all four identities, then check the lineage and both fences. | outbox_settlement_rules::debt_origin_lineage
    fn validate(&self) -> Result<(), WriterError> {
        if !identities_valid(&[
            debt_resource_text(&self.resource).0,
            self.sandbox_id.as_str(),
            self.owner_id.as_str(),
            &self.op_id,
        ]) {
            return Err(WriterError::Invalid("empty or malformed identity"));
        }
        if !debt_origin_lineage(
            &self.resource,
            self.sandbox_id.as_str(),
            self.op_fence,
            self.write_fence,
        ) {
            return Err(WriterError::Invalid("origin lineage"));
        }
        signed(self.write_fence)?;
        Ok(())
    }

    // formal: no decision — Store the checked origin under the key of its debt.
    fn envelope(&self, kind: CompensationDebtKind) -> Result<Document, WriterError> {
        self.validate()?;
        let key = self.debt_key(kind);
        Ok(doc! {
            "_id": &key, "debt_key": &key, "kind": kind.as_str(),
            "resource_kind": debt_resource_text(&self.resource).1, "resource_id": debt_resource_text(&self.resource).0,
            "sandbox_id": self.sandbox_id.as_str(), "owner_id": self.owner_id.as_str(),
            "op_id": &self.op_id, "op_fence": signed(self.op_fence)?,
            "shard_id": i32::from(self.shard_id()),
        })
    }

    // formal: no decision — Name the debt by key, kind and original fence.
    fn reference(&self, kind: CompensationDebtKind) -> DebtRef {
        DebtRef {
            key: self.debt_key(kind),
            kind,
            origin_fence: self.op_fence,
        }
    }

    // formal: core — Read the stored key and compare it with the key of this origin. | outbox_record_rules::mint_guard_payload
    fn mint_guard_key<'a>(&self, payload: &'a Document) -> Option<&'a str> {
        let key = payload.get_str("mint_op_id").ok()?;
        mint_guard_payload(
            &self.resource,
            payload.len(),
            key,
            self.key_tree().credential_issuance_key().as_str(),
        )
        .then_some(key)
    }
}

pub trait GuardStorageExt {
    fn envelope(&self) -> Result<Document, WriterError>;
}

impl GuardStorageExt for GuardRef {
    // formal: core — Compare both stored keys with the keys of the origin. | outbox_record_rules::mint_guard_identity
    fn envelope(&self) -> Result<Document, WriterError> {
        if !mint_guard_identity(
            &self.origin.resource,
            (&self.debt_key, &self.origin.debt_key(CREDENTIAL)),
            (
                self.mint_key.as_str(),
                self.origin.key_tree().credential_issuance_key().as_str(),
            ),
        ) {
            return Err(WriterError::Invalid("mint guard identity"));
        }
        let mut envelope = self.origin.envelope(CREDENTIAL)?;
        envelope.insert("payload", doc! {"mint_op_id": self.mint_key.as_str()});
        Ok(envelope)
    }
}

pub trait MintIdentityStorageExt {
    fn validate(&self) -> Result<(), WriterError>;
    fn target(&self, mint_op_id: &str) -> CredentialTarget;
}

impl MintIdentityStorageExt for PreparedMintIdentity {
    // formal: core — Name the provider, then check the request digest. | rules::history_digest_valid
    fn validate(&self) -> Result<(), WriterError> {
        nonempty(&self.provider_identity)?;
        if !digest(&self.request_digest) {
            return Err(WriterError::Invalid("prepared mint digest"));
        }
        Ok(())
    }

    // formal: no decision — Name the original mint request.
    fn target(&self, mint_op_id: &str) -> CredentialTarget {
        CredentialTarget::Mint {
            mint_op_id: mint_op_id.to_owned(),
            provider_identity: self.provider_identity.clone(),
            request_digest: self.request_digest.clone(),
        }
    }
}

/// U4 can retain the runtime allocation even when no home request was recorded.
// formal: core — Read the three allocations, then check scope, reference and generation in this order. | outbox_record_rules::historical_home_recorded
pub fn validate_migrated_home(
    payload: &Document,
    sandbox_id: &str,
    owner_id: &str,
) -> Result<(), WriterError> {
    let home = optional_document(payload, "legacy_home")?;
    let runtime = optional_document(payload, "legacy_runtime")?;
    let reservation = optional_document(payload, "legacy_runtime_provision")?;
    if !historical_home_recorded(home.is_some(), runtime.is_some(), reservation.is_some()) {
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
    if payload.contains_key("home_pvc")
        && !explicit_historical_home_reference_matches(
            string(payload, "home_pvc")?,
            storage_reference,
        )
    {
        return Err(WriterError::Invalid("historical home reference"));
    }
    if let Some(runtime) = runtime {
        string(runtime, "runtime_id")?;
    }
    if let Some(reservation) = reservation {
        string(reservation, "operation_id")?;
        if !historical_generation(integer(reservation, "generation")?) {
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

// formal: core — Compare each recorded owner and Sandbox field, and refuse at the first difference. | home_retirement_rules::historical_home_identity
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
        if row.contains_key(field)
            && historical_home_identity(Some(expected), string(row, field)?).is_none()
        {
            return Err(WriterError::Invalid("historical home allocation scope"));
        }
    }
    Ok(())
}

// formal: core — Compare the repeated fields, then ask for the complete check when full evidence is stored. | outbox_record_rules::historical_home_is_complete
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
        validate_repeated_field(records, field)?;
    }

    let storage = receipt
        .map(|receipt| string(receipt, "storage_reference"))
        .transpose()?;
    let native_pool = historical_optional_document(home, "native_pool")?;
    let native_authority = receipt
        .map(|receipt| historical_optional_document(receipt, "native_authority"))
        .transpose()?
        .flatten();
    let stores = |record: Option<&Document>, field: &str| {
        record.is_some_and(|record: &Document| record.contains_key(field))
    };
    let full_receipt = recorded_in_any(
        stores(receipt, "volume_id"),
        stores(receipt, "storage_generation"),
        stores(receipt, "request_sha256"),
    );
    // Reference-only receipts predate the full request digest and native custody.
    if historical_home_is_complete(
        recorded_in_any(
            stores(Some(home), "request_sha256"),
            stores(Some(request), "request_sha256"),
            stores(receipt, "request_sha256"),
        ),
        full_receipt,
        native_pool.is_some(),
        native_authority.is_some(),
    ) {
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
            if historical_home_identity(Some(&digest), string(record, "request_sha256")?).is_none()
            {
                return Err(WriterError::Invalid("historical home receipt digest"));
            }
        }
        validate_native_home_identity(
            &request,
            native_pool,
            receipt.map(|receipt| (receipt, full_receipt)),
            storage,
            runtime,
        )?;
    }
    Ok(storage)
}

// formal: no decision — Name a stored copy, an absent one or one that cannot be read.
fn stored_copy<'a>(read: &Result<Option<&'a str>, WriterError>) -> RecordedText<'a> {
    match read {
        Ok(Some(text)) => RecordedText::Text(text),
        Ok(None) => RecordedText::Absent,
        Err(_) => RecordedText::Damaged,
    }
}

// formal: core — Read the copies of one field in the order Home, request, receipt and report the first that differs or cannot be read. | outbox_record_rules::repeated_identity
fn validate_repeated_field(
    records: [Option<&Document>; 3],
    field: &str,
) -> Result<(), WriterError> {
    let [home, request, receipt] = records.map(|record| match record {
        Some(record)
            if historical_field_recorded(
                record.contains_key(field),
                field == "scope",
                record.get(field) == Some(&Bson::Null),
            ) =>
        {
            string(record, field).map(Some)
        }
        _ => Ok(None),
    });
    match repeated_identity(
        stored_copy(&home),
        stored_copy(&request),
        stored_copy(&receipt),
    ) {
        RepeatedIdentity::Agreed => Ok(()),
        RepeatedIdentity::Different => Err(WriterError::Invalid(
            "historical home request and receipt identity",
        )),
        // The first refusal in the same order is the one that decided.
        RepeatedIdentity::Damaged => home
            .and(request)
            .and(receipt)
            .and(Err(WriterError::Invalid("stored string"))),
    }
}

// formal: core — Read the document, and take null for absent. | outbox_record_rules::historical_field_recorded
fn historical_optional_document<'a>(
    row: &'a Document,
    field: &str,
) -> Result<Option<&'a Document>, WriterError> {
    let null = row.get(field) == Some(&Bson::Null);
    if !historical_field_recorded(row.contains_key(field), true, null) {
        return Ok(None);
    }
    optional_document(row, field)
}

// formal: no decision — Remove the repeated fields, which are compared before, and decode the request.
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

// formal: core — Check the recorded pool, then the receipt, its Claims, its members and the runtime. | outbox_record_rules::historical_pool_identity
fn validate_native_home_identity(
    request: &layer3_adapter::HomeVolumeRequest,
    pool: Option<&Document>,
    receipt: Option<(&Document, bool)>,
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
        let recorded = |claim: &NativePoolClaim| {
            (
                claim.request == pool.request,
                valid_native_claim_identity(claim),
            )
        };
        if !historical_pool_identity(HistoricalPool {
            home: &pool.request.home == request,
            policy: pool.request.pool.spec.home == request.policy,
            generation: pool.request.runtime_generation,
            cleanup: cleanup.map(|cleanup| cleanup.request == pool.request),
            claim: pool.claim.as_ref().map(recorded),
            cleanup_claim: cleanup_claim.map(recorded),
            claims_agree: pool
                .claim
                .as_ref()
                .zip(cleanup_claim)
                .map(|(claim, cleanup)| same_recorded_claim(claim, cleanup)),
        }) {
            return Err(invalid());
        }
        let member = historical_storage_member(
            pool.claim
                .as_ref()
                .map(|claim| claim.sandbox_name.as_deref()),
            cleanup_claim.map(|claim| claim.sandbox_name.as_deref()),
        );
        if !historical_storage_reference_matches(
            storage.map(str::as_bytes),
            member.map(str::as_bytes),
        ) {
            return Err(invalid());
        }
    }
    let Some((receipt, full)) = receipt else {
        return Ok(());
    };
    let native = request.policy.is_native_vct();
    let authority = historical_optional_document(receipt, "native_authority")?.is_some();
    if reference_only_receipt(native, full, authority) {
        return Ok(());
    }
    let mut receipt = receipt.clone();
    for field in ["sandbox_id", "owner", "owner_id", "scope"] {
        receipt.remove(field);
    }
    let receipt: layer3_adapter::HomeVolumeReceipt = super::decode(&receipt)?;
    receipt.validate_for(request).map_err(|_| invalid())?;
    if !not_refused(
        receipt
            .native_authority
            .as_deref()
            .map(valid_native_home_origin),
    ) {
        return Err(invalid());
    }
    if let (Some(pool), Some(origin)) = (&pool, &receipt.native_authority) {
        let cleanup = pool.cleanup.as_ref();
        let same = |claim: &NativePoolClaim| same_recorded_claim(claim, &origin.claim);
        if !historical_receipt_claims(
            origin.claim.request == pool.request,
            pool.claim.as_ref().map(same),
            cleanup.and_then(|cleanup| cleanup.claim.as_ref()).map(same),
        ) {
            return Err(invalid());
        }
        if let Some(cleanup) = cleanup {
            let members = cleanup
                .members
                .iter()
                .map(|member| {
                    (
                        member.name.as_str(),
                        member.uid.as_str(),
                        member.pvc_uid.as_deref(),
                    )
                })
                .collect::<Vec<_>>();
            if !historical_home_members_agree(
                (
                    origin.claim.sandbox_name.as_deref(),
                    &origin.sandbox_uid,
                    &origin.pvc_uid,
                ),
                &members,
            ) {
                return Err(invalid());
            }
        }
    }
    if let Some((native, runtime)) = receipt.native_authority.as_ref().zip(runtime) {
        let handle = RuntimeHandle::new(string(runtime, "runtime_id")?);
        let observed = match native_member_identity(&handle).map_err(|_| invalid())? {
            Some((name, uid)) => (name, Some(uid)),
            None => (handle.as_str(), None),
        };
        if let Some(expected) = historical_home_generation_target(
            (
                native.claim.sandbox_name.as_deref(),
                &native.sandbox_uid,
                native.claim.request.runtime_generation,
            ),
            observed,
            runtime.contains_key("provision_generation"),
        ) {
            if !same_generation(integer(runtime, "provision_generation")?, signed(expected)?) {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

// formal: core — Borrow all four original provider coordinates for the shared Claim check. | home_retirement_rules::native_home_claim_coordinates
pub fn valid_native_claim_identity(claim: &NativePoolClaim) -> bool {
    native_home_claim_coordinates(
        &claim.name,
        &claim.uid,
        &claim.resource_version,
        claim.sandbox_name.as_deref(),
    )
}

// formal: core — Check the Claim, its request and both attachment names. | outbox_record_rules::native_origin_is_valid
pub fn valid_native_home_origin(
    origin: &layer3_adapter::agent_sandbox::NativePoolHomeOrigin,
) -> bool {
    native_origin_is_valid(
        valid_native_claim_identity(&origin.claim),
        origin.claim.request.validate().is_ok(),
        native_home_attachment_coordinates(&origin.sandbox_uid, &origin.pvc_uid),
    )
}

// formal: core — Borrow both exact identities from the original Adapter records. | home_retirement_rules::recorded_claims_agree
fn same_recorded_claim(left: &NativePoolClaim, right: &NativePoolClaim) -> bool {
    recorded_claims_agree(
        (&left.name, &left.uid, left.sandbox_name.as_deref()),
        (&right.name, &right.uid, right.sandbox_name.as_deref()),
    )
}

// formal: core — Pass the exact bytes to the shared digest form. | rules::history_digest_valid
pub fn digest(value: &str) -> bool {
    crate::rules::history_digest_valid(value.as_bytes())
}

// formal: core — Preserve the stored identity error selected by the proved text predicate. | outbox_claim_metadata::outbox_identity_text_valid
pub fn nonempty(value: &str) -> Result<(), WriterError> {
    if !crate::outbox_claim_metadata::outbox_identity_text_valid(value) {
        return Err(WriterError::Invalid("empty or malformed identity"));
    }
    Ok(())
}
