use super::*;
use layer2_core::resource_access::ResourceOwner;
use layer2_core::SubjectId;
use serde::Serialize;
use sha2::{Digest as _, Sha256};

pub(super) use cma_access::execution_erasure::ErasureKeys;
pub(in crate::store) use cma_access::execution_erasure::ERASURE_KEYS;
use cma_access::execution_erasure::{
    check_retained_grant_origin, check_retained_member_target, check_retained_revocation_keys,
    read_keys, retained_grant_keys, retained_grant_pair,
};
pub(super) use cma_access::execution_records::{decode, encode, update_record};

// formal: blocked — Hash the exact retained personal owner in the execution basis. | Serde JSON and SHA-256 | retained_erasure_basis selects whether the hash is required and binds both inputs; check_retained_erasure_owner checks the resulting digest. | store::resource_access::execution::compat_tests::member_and_effect_enforce_v1_attribution_for_each_authority
fn check_basis(keys: &ErasureKeys, basis: &wire::ExecutionBasisV1) -> ExecutionResult<()> {
    use cma_access::execution_erasure::{check_retained_erasure_owner, retained_erasure_basis};

    if let Some(owner) = retained_erasure_basis(&keys.retained_keys(), basis)? {
        let subject = SubjectId::new(owner.subject);
        let observed = hash(&ResourceOwner::Person { subject })?;
        check_retained_erasure_owner(&owner, &observed)?;
    }
    Ok(())
}

pub(super) fn grant_document(value: &GrantControlV1) -> ExecutionResult<Document> {
    value.validate()?;
    let mut document = encode(value.key.origin.as_str(), value)?;
    document.insert("revision", value.revision.get() as i64);
    Ok(document)
}
pub(super) fn read_grant(document: &Document) -> ExecutionResult<GrantControlV1> {
    let value = decode(document)?;
    let keys = read_keys(document, grant_document(&value)?)?;
    retained_grant_keys(keys.as_ref().map(ErasureKeys::retained_keys), &value.key)?;
    Ok(value)
}

pub(super) fn grant_receipt_id(origin: &wire::Digest) -> String {
    format!("grant_receipt:{}", origin.as_str())
}

pub(super) fn grant_receipt(control: &GrantControlV1) -> Document {
    doc! {"_id":grant_receipt_id(&control.key.origin), "protocol":1_i32,
    "origin":control.key.origin.as_str(), "share_id":control.key.share_id.as_str(),
    "epoch":control.epoch.get() as i64}
}

pub(super) fn grant_pair(
    origin: &wire::Digest,
    control: Option<&Document>,
    receipt: Option<&Document>,
) -> ExecutionResult<Option<GrantControlV1>> {
    let Some((control_row, receipt)) = retained_grant_pair(control, receipt)? else {
        return Ok(None);
    };
    let keys = control_row.get(ERASURE_KEYS);
    let control = read_grant(control_row)?;
    let mut expected = grant_receipt(&control);
    expected.extend(keys.map(|keys| (ERASURE_KEYS.to_owned(), keys.clone())));
    check_retained_grant_origin(origin, &control.key)?;
    if expected != *receipt {
        return Err(ExecutionError::Corrupt);
    }
    Ok(Some(control))
}

pub(super) fn member_document(value: &ExecutionRecordV1) -> ExecutionResult<Document> {
    value.validate()?;
    let mut document = encode(value.registration.as_str(), value)?;
    if let Some(family) = value.basis.family() {
        document.insert("family_origin", family.origin.as_str());
        document.insert("generation", family.generation.get() as i64);
    }
    document.insert("ordinal", i64::from(value.ordinal));
    Ok(document)
}
pub(super) fn read_member(document: &Document) -> ExecutionResult<ExecutionRecordV1> {
    let value = decode(document)?;
    if let Some(keys) = read_keys(document, member_document(&value)?)? {
        check_basis(&keys, &value.basis)?;
        check_retained_member_target(&keys.retained_keys(), &value.target)?;
    }
    Ok(value)
}

pub(super) fn operation_document(value: &RevocationOperationV1) -> ExecutionResult<Document> {
    value.validate()?;
    let mut document = encode(value.key.operation_id.as_str(), value)?;
    document.insert(
        "phase",
        match value.phase {
            RevocationPhaseV1::Pending => "pending",
            RevocationPhaseV1::Effective { .. } => "effective",
        },
    );
    Ok(document)
}
pub(super) fn read_operation(document: &Document) -> ExecutionResult<RevocationOperationV1> {
    let value = decode(document)?;
    if let Some(keys) = read_keys(document, operation_document(&value)?)? {
        let intent = &value.intent;
        check_retained_revocation_keys(
            &keys.retained_keys(),
            &value.key,
            &intent.sandbox_id,
            &intent.owner,
            &intent.actor,
        )?;
    }
    Ok(value)
}

pub(super) fn hash(value: &impl Serialize) -> ExecutionResult<wire::Digest> {
    let bytes = serde_json::to_vec(value).map_err(|_| ExecutionError::Corrupt)?;
    wire::Digest::new(&format!("{:x}", Sha256::digest(bytes))).map_err(Into::into)
}
pub(super) fn effect_id(intent: &wire::EffectIntentV1) -> ExecutionResult<wire::Digest> {
    hash(&(
        "resource-effect-identity-v1",
        &intent.registration,
        &intent.effect_id,
    ))
}
pub(super) fn effect_document(value: &EffectRecordV1) -> ExecutionResult<Document> {
    value.validate()?;
    let mut document = encode(effect_id(&value.permission.intent)?.as_str(), value)?;
    document.insert(
        "registration",
        value.permission.intent.registration.as_str(),
    );
    document.insert("ordinal", value.permission.ledger_sequence.get() as i64);
    Ok(document)
}
pub(super) fn read_effect(document: &Document) -> ExecutionResult<EffectRecordV1> {
    let value = decode(document)?;
    if let Some(keys) = read_keys(document, effect_document(&value)?)? {
        check_basis(&keys, &value.permission.intent.grant)?;
    }
    Ok(value)
}

impl MongoResourceExecutionStore {
    pub(super) async fn member_in(
        &self,
        registration: &wire::Digest,
        session: &mut ClientSession,
    ) -> TxnResult<ExecutionRecordV1> {
        let document = self.member_row_in(registration, session).await?;
        Ok(read_member(&document)?)
    }
    pub(super) async fn member_row_in(
        &self,
        registration: &wire::Digest,
        session: &mut ClientSession,
    ) -> TxnResult<Document> {
        Ok(self
            .collections
            .members
            .find_one(doc! {"_id":registration.as_str()})
            .session(session)
            .await?
            .ok_or(ExecutionError::AuthorityChanged)?)
    }
    pub(super) async fn save_member(
        &self,
        member: &ExecutionRecordV1,
        session: &mut ClientSession,
    ) -> TxnResult<()> {
        let result = self
            .collections
            .members
            .update_one(
                doc! {"_id":member.registration.as_str()},
                update_record(member_document(member)?),
            )
            .session(session)
            .await?;
        if result.matched_count != 1 {
            return Err(ExecutionError::Corrupt.into());
        }
        Ok(())
    }
    pub(super) async fn operation_in(
        &self,
        id: &wire::Digest,
        session: &mut ClientSession,
    ) -> TxnResult<RevocationOperationV1> {
        let document = self
            .collections
            .operations
            .find_one(doc! {"_id":id.as_str()})
            .session(session)
            .await?
            .ok_or(ExecutionError::AuthorityChanged)?;
        Ok(read_operation(&document)?)
    }
    pub(super) async fn grant_in(
        &self,
        family: &wire::GrantFamilyKey,
        epoch: wire::Generation,
        session: &mut ClientSession,
    ) -> TxnResult<GrantControlV1> {
        match self.collections.grant_in(&family.origin, session).await? {
            Some(control) => {
                control.require_open(family, epoch)?;
                Ok(control)
            }
            None if family.generation.get() == 1 => Ok(GrantControlV1 {
                protocol: 1,
                key: family.clone(),
                epoch,
                revision: wire::Generation::new(1)?,
                members: 0,
                state: GrantStateV1::Open,
            }),
            None => Err(ExecutionError::Corrupt.into()),
        }
    }
    pub(super) async fn write_grant(
        &self,
        control: &GrantControlV1,
        new_keys: Option<Document>,
        session: &mut ClientSession,
    ) -> TxnResult<()> {
        let mut next = grant_document(control)?;
        if self
            .collections
            .grant_in(&control.key.origin, session)
            .await?
            .is_none()
        {
            // The immutable origin receipt distinguishes a new family from a
            // lost Closing/tombstone row, including a family with no members.
            let mut receipt = grant_receipt(control);
            if let Some(keys) = new_keys {
                next.insert(ERASURE_KEYS, keys.clone());
                receipt.insert(ERASURE_KEYS, keys);
            }
            self.collections
                .grants
                .insert_one(receipt)
                .session(&mut *session)
                .await?;
        }
        self.collections
            .grants
            .update_one(
                doc! {"_id":control.key.origin.as_str()},
                update_record(next),
            )
            .upsert(true)
            .session(session)
            .await?;
        Ok(())
    }
}
