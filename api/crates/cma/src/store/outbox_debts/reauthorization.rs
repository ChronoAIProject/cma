//! Owner reauthorization admission recorded on a parked credential debt. The
//! qualified replacement grant is mutable claim metadata: it never joins the
//! exact effect predicate, and only a live claim's revision CAS replaces it.

use super::*;
use cma_sandbox_ops::outbox_candidate_rules::candidate_sealed_grant;
use cma_sandbox_ops::outbox_debt_rules::outbox_claim_revision;
use layer2_core::sandbox::{RetirementAuthorityVersion, Sandbox};

pub(super) const ADMISSION: &str = "reauthorization_admission";

fn invalid() -> WriterError {
    WriterError::Invalid("reauthorization admission")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex<const N: usize>(value: &str) -> Result<[u8; N], WriterError> {
    let mut bytes = [0; N];
    if value.len() != N * 2
        || !value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(invalid());
    }
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16).map_err(|_| invalid())?;
    }
    Ok(bytes)
}

pub(super) fn encode_admission(
    version: &RetirementAuthorityVersion,
) -> Result<Document, WriterError> {
    let mut admission = doc! {
        "grant_id": hex(&version.grant),
        "scope_digest": hex(&version.scope),
        "granted_at_ms": i64::try_from(version.granted_at_ms).map_err(|_| invalid())?,
    };
    match version.token_generation {
        Some(0) => return Err(invalid()),
        Some(generation) => {
            admission.insert("token_generation", signed(generation)?);
        }
        None => {}
    }
    Ok(admission)
}

pub(super) fn decode_admission(
    row: &Document,
) -> Result<Option<RetirementAuthorityVersion>, WriterError> {
    let Some(raw) = row.get(ADMISSION) else {
        return Ok(None);
    };
    let admission = raw.as_document().ok_or_else(invalid)?;
    let known = [
        "grant_id",
        "scope_digest",
        "granted_at_ms",
        "token_generation",
    ];
    if admission
        .keys()
        .any(|field| !known.contains(&field.as_str()))
    {
        return Err(invalid());
    }
    let text = |field| admission.get_str(field).map_err(|_| invalid());
    let token_generation = match admission.get("token_generation") {
        None => None,
        Some(Bson::Int64(generation)) => {
            Some(outbox_claim_revision(Some(*generation)).ok_or_else(invalid)?)
        }
        Some(_) => return Err(invalid()),
    };
    Ok(Some(RetirementAuthorityVersion {
        grant: unhex(text("grant_id")?)?,
        scope: unhex(text("scope_digest")?)?,
        granted_at_ms: u64::try_from(admission.get_i64("granted_at_ms").map_err(|_| invalid())?)
            .map_err(|_| invalid())?,
        token_generation,
    }))
}

/// The unanimous original owner grant captured by the retirement seal for
/// every target of this debt. Missing or disagreeing evidence yields none.
// formal: core — Pass every original target version to the proved unanimous grant selection. | cma_sandbox_ops::outbox_candidate_rules::candidate_sealed_grant
pub(super) fn sealed_grant(
    authority: &SealedCredentialAuthority,
) -> Option<RetirementAuthorityVersion> {
    let grants: Vec<_> = authority
        .targets
        .iter()
        .map(|entry| entry.original_grant.map(Into::into))
        .collect();
    candidate_sealed_grant(&grants).map(|version| RetirementAuthorityVersion {
        grant: version.grant,
        scope: version.scope,
        granted_at_ms: version.granted_at_ms,
        token_generation: version.token_generation,
    })
}

impl OutboxDebtStore {
    /// The debt owner's Sandbox, whose current service scope the owner token
    /// source observes. Its latest scope never replaces the sealed baseline.
    pub(crate) async fn owner_sandbox(
        &self,
        debt: &DebtCandidate,
    ) -> Result<Option<Sandbox>, WriterError> {
        let row = self
            .rows
            .client()
            .database(&self.rows.namespace().db)
            .collection::<Document>("sandboxes")
            .find_one(doc! {"_id": &debt.sandbox_id, "owner": debt.owner_id.as_str()})
            .await?;
        row.map(|row| crate::store::sandboxes::read_sandbox(&row))
            .transpose()
            .map_err(|_| WriterError::Invalid("credential debt owner sandbox"))
    }
}
