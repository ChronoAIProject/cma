//! Validated persistence representation for credential issuance obligations.

use layer2_core::{seconds_from_rfc3339, SandboxId, SubjectId};
use mongodb::{
    bson::{self, doc, Document},
    options::ReadConcern,
    Client, Collection,
};
use serde::de::DeserializeOwned;

use super::rules::{
    credential_issuance_presence, credential_issuance_receipt_accepted,
    credential_issuance_row_matches, credential_issuance_usable, IssuanceEvidence,
    IssuancePresence, IssuanceRecord,
};
use super::{CredentialCustodyError, CredentialIssuance, IssuanceIdentity};
use crate::{
    retired_credentials::identity::{valid_issuance_digest, valid_issuance_mint_id},
    DOCUMENT_SCHEMA_VERSION,
};

const RECEIPT: &str = "retirement_receipt";

/// Why a transaction on credential custody wrote nothing.
#[derive(Debug)]
pub enum IssuanceWriteError {
    Custody(CredentialCustodyError),
    Driver(mongodb::error::Error),
}

impl From<CredentialCustodyError> for IssuanceWriteError {
    // formal: no decision — Carry a refusal of custody unchanged.
    fn from(error: CredentialCustodyError) -> Self {
        Self::Custody(error)
    }
}

impl From<mongodb::error::Error> for IssuanceWriteError {
    // formal: no decision — Carry a driver error unchanged.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

impl From<IssuanceWriteError> for CredentialCustodyError {
    // formal: blocked — Keep a refusal and report a driver error by its text. | MongoDB driver error | The verifier does not see the text of the error; the test passes both kinds. | rejected_mint::a_write_error_keeps_the_refusal_or_the_text
    fn from(error: IssuanceWriteError) -> Self {
        match error {
            IssuanceWriteError::Custody(error) => error,
            IssuanceWriteError::Driver(error) => unavailable(error),
        }
    }
}

// formal: core — Read a stored issuance, check its fields and require its own row. | credential_issuance::rules::credential_issuance_row_matches
pub fn decode(row: Document) -> Result<CredentialIssuance, CredentialCustodyError> {
    let intent: CredentialIssuance =
        bson::deserialize_from_bson(row.get("record").cloned().ok_or_else(corrupt)?)
            .map_err(|_| corrupt())?;
    validate(&intent)?;
    if !credential_issuance_row_matches(
        row.get_i64("document_schema_version").ok(),
        row.get_str("_id").ok(),
        intent.sandbox_id.as_str(),
    ) {
        return Err(corrupt());
    }
    Ok(intent)
}

// formal: core — Check the identifiers and the times of an issuance and pass its fields to the selection. | credential_issuance::rules::credential_issuance_usable
pub fn validate(intent: &CredentialIssuance) -> Result<(), CredentialCustodyError> {
    let evidence = match &intent.identity {
        IssuanceIdentity::Prepared {
            provider_identity,
            request_digest,
        } => IssuanceEvidence::Prepared {
            provider: valid_issuance_digest(provider_identity),
            request: valid_issuance_digest(request_digest),
        },
        IssuanceIdentity::LegacyUnobserved => IssuanceEvidence::LegacyUnobserved,
    };
    if !credential_issuance_usable(IssuanceRecord {
        operation_valid: valid_issuance_mint_id(&intent.operation_id),
        generation: intent.generation,
        holder_named: !intent.original_holder.is_empty(),
        fence: intent.original_fence,
        evidence,
        state: intent.state,
        granted_at_ms: intent.owner_authority.map(|version| version.granted_at_ms),
        created_valid: seconds_from_rfc3339(&intent.created_at).is_some(),
        next_check_valid: seconds_from_rfc3339(&intent.next_check_at).is_some(),
    }) {
        return Err(corrupt());
    }
    Ok(())
}

// formal: blocked — Store an issuance under its Sandbox with the known schema. | BSON and Serde | Only the error of the encoder is returned early; the test reads the three fields of the stored row and changes each of them. | credential_issuance::a_row_must_have_the_known_schema_and_its_own_sandbox
pub fn document(intent: &CredentialIssuance) -> Result<Document, CredentialCustodyError> {
    Ok(doc! {
        "_id": intent.sandbox_id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "record": bson::serialize_to_document(intent).map_err(unavailable)?,
    })
}

// formal: core — Check an issuance before it is stored. | credential_issuance::rules::credential_issuance_usable
pub fn checked_document(intent: &CredentialIssuance) -> Result<Document, CredentialCustodyError> {
    validate(intent)?;
    document(intent).map_err(|_| corrupt())
}

/// Read a historical inline retirement receipt for the credential purge.
// formal: core — Read the stored receipt and require it to match the request of this issuance. | credential_issuance::rules::credential_issuance_receipt_accepted
pub fn decode_receipt<R: DeserializeOwned>(
    row: &Document,
    intent: &CredentialIssuance,
    matches: fn(&R, &str, &SubjectId, &str) -> bool,
) -> Result<Option<R>, CredentialCustodyError> {
    let Some(value) = row.get(RECEIPT) else {
        return Ok(None);
    };
    let receipt: R = bson::deserialize_from_bson(value.clone()).map_err(|_| corrupt())?;
    let request = match &intent.identity {
        IssuanceIdentity::Prepared { request_digest, .. } => Some(matches(
            &receipt,
            &intent.operation_id,
            &intent.owner,
            request_digest,
        )),
        IssuanceIdentity::LegacyUnobserved => None,
    };
    if !credential_issuance_receipt_accepted(intent.state, request) {
        return Err(corrupt());
    }
    Ok(Some(receipt))
}

/// Read the issuance of a Sandbox from one snapshot.
// formal: core — Read the issuance, then the marker of its Sandbox only if it is missing. | credential_issuance::rules::credential_issuance_presence
pub async fn read(
    client: &Client,
    intents: &Collection<Document>,
    sandboxes: &Collection<Document>,
    sandbox: &SandboxId,
) -> Result<Option<CredentialIssuance>, CredentialCustodyError> {
    let mut session = client
        .start_session()
        .snapshot(true)
        .await
        .map_err(unresolved)?;
    let intent = intents
        .find_one(doc! {"_id":sandbox.as_str()})
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(unresolved)?
        .map(decode)
        .transpose()?;
    let mut presence = credential_issuance_presence(intent.is_some(), None);
    if presence == IssuancePresence::CheckMarker {
        let marked = sandboxes
            .find_one(doc! {
                "_id":sandbox.as_str(), "credential_issuance_fence":{"$exists":true}
            })
            .projection(doc! {"_id":1})
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await
            .map_err(unresolved)?
            .is_some();
        presence = credential_issuance_presence(false, Some(marked));
    }
    if presence == IssuancePresence::Lost {
        return Err(CredentialCustodyError::Unavailable(
            "credential intent is missing behind a retained issuance marker".into(),
        ));
    }
    Ok(intent)
}

// formal: no decision — Name the fixed refusal of a stored issuance.
pub fn corrupt() -> CredentialCustodyError {
    CredentialCustodyError::Corrupt("credential issuance custody refused".into())
}

// formal: no decision — Hide a driver error behind the fixed unresolved outcome.
pub fn unresolved(_: mongodb::error::Error) -> CredentialCustodyError {
    CredentialCustodyError::Unavailable("credential issuance outcome is unresolved".into())
}

// formal: no decision — Report an error by its text.
pub fn unavailable(error: impl std::fmt::Display) -> CredentialCustodyError {
    CredentialCustodyError::Unavailable(error.to_string())
}
