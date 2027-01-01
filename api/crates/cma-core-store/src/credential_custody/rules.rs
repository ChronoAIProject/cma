//! Which stored credential may be opened, used or kept, and which waiting revocation is valid.

use cma_runtime_wire::has_non_whitespace;
use cma_types::StoreError;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::rules::lower_hex_64;
use crate::DOCUMENT_SCHEMA_VERSION;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Only an unavailable store can be retried, and its own detail is preserved.
#[cfg_attr(verus_keep_ghost, verus_spec(detail => ensures unavailable_detail_rule(error, detail)))]
pub fn unavailable_detail(error: &StoreError) -> Option<&str> {
    match error {
        StoreError::Unavailable(detail) => Some(detail.as_str()),
        StoreError::Malformed(_)
        | StoreError::ReferenceUnavailable(_)
        | StoreError::RevisionConflict { .. } => None,
    }
}

/// What a stored row shows before anyone trusts its content.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustodyRow {
    Usable,
    /// The row has an unknown form or lacks a part that it must have.
    Unsupported,
    /// The row stands under a name that its own content does not give.
    Renamed,
}

// Rule — A stored credential is opened only in the known form, for a positive generation and under its own name.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures sealed_credential_rule(schema, generation, ids, row)))]
pub fn sealed_credential(schema: i64, generation: i64, ids: (&str, &str)) -> CustodyRow {
    if schema != DOCUMENT_SCHEMA_VERSION || generation <= 0 {
        CustodyRow::Unsupported
    } else if ids.0 == ids.1 {
        CustodyRow::Usable
    } else {
        CustodyRow::Renamed
    }
}

/// A stored revocation of a provider key.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RevocationRow<'a> {
    pub schema: i64,
    pub sandbox: &'a str,
    pub owner: &'a str,
    /// Whether the issuer gives out keys of this form.
    pub key_valid: bool,
    /// The stored name, then the name that the content gives.
    pub ids: (&'a str, &'a str),
}

// Rule — A waiting revocation names its Sandbox, its owner and a valid provider key, and stands under its own name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures waiting_revocation_rule(row, result)))]
pub fn waiting_revocation(row: RevocationRow<'_>) -> CustodyRow {
    if row.schema != DOCUMENT_SCHEMA_VERSION
        || !has_non_whitespace(row.sandbox)
        || !has_non_whitespace(row.owner)
        || !row.key_valid
    {
        CustodyRow::Unsupported
    } else if row.ids.0 == row.ids.1 {
        CustodyRow::Usable
    } else {
        CustodyRow::Renamed
    }
}

/// Where a credential records the digest of its secret.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum RecordedSecret<'a> {
    /// The platform issued the credential. Its issuer knows the secret.
    Issued,
    /// The name of the key ends with the digest.
    InKeyName(&'a str),
    Digest(&'a str),
}

// Rule — A secret that a person supplied has exactly the digest that its credential records.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures recorded_secret_rule(recorded, digest, proved)))]
pub fn recorded_secret_matches(recorded: RecordedSecret<'_>, digest: Option<&str>) -> bool {
    match (recorded, digest) {
        (RecordedSecret::Issued, _) => true,
        (RecordedSecret::InKeyName(name), Some(digest)) => {
            let mut expected = "provided-".to_owned();
            expected.push_str(digest);
            expected.as_str() == name
        }
        (RecordedSecret::Digest(recorded), Some(digest)) => recorded == digest,
        (_, None) => false,
    }
}

// Rule — A credential fits its source only when the source accepts it, its secret is proved, and a route belongs to a credential of the platform and is valid.
#[cfg_attr(verus_keep_ghost, verus_spec(fits =>
    ensures credential_source_rule(accepted, managed, route_valid, secret_proved, fits)
))]
pub fn credential_fits_source(
    accepted: bool,
    managed: bool,
    route_valid: Option<bool>,
    secret_proved: bool,
) -> bool {
    let route = match route_valid {
        Some(valid) => valid && managed,
        None => true,
    };
    accepted && route && secret_proved
}

/// A credential without its secret, as the checks see it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct CustodyCredential<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub generation: u64,
    /// Whether the issuer gives out keys of this form.
    pub key_valid: bool,
    pub state_version: i64,
    /// Whether the credential fits its source.
    pub fits_source: bool,
    /// Whether the platform issued the credential itself.
    pub managed: bool,
    /// Seconds since 1970, when the stored text is a time.
    pub issued: Option<u64>,
    pub expires: Option<u64>,
    pub fingerprint: &'a [u8],
}

// Rule — A credential is used only when each part is valid, it fits its source, and one that the platform issued ends after it began.
#[cfg_attr(verus_keep_ghost, verus_spec(usable => ensures usable_credential_rule(credential, usable)))]
pub fn credential_usable(credential: CustodyCredential<'_>) -> bool {
    let lifetime = match (credential.issued, credential.expires) {
        (Some(issued), Some(expires)) => !credential.managed || issued < expires,
        (Some(_), None) => !credential.managed,
        (None, _) => false,
    };
    has_non_whitespace(credential.sandbox)
        && has_non_whitespace(credential.owner)
        && credential.generation > 0
        && credential.key_valid
        && credential.state_version > 0
        && credential.fits_source
        && lifetime
        && lower_hex_64(credential.fingerprint)
}

// Rule — A generation is stored only when a signed number can hold it, and unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(stored => ensures signed_generation_rule(generation, stored)))]
pub fn signed_generation(generation: u64) -> Option<i64> {
    if generation <= i64::MAX as u64 {
        Some(generation as i64)
    } else {
        None
    }
}

// Rule — A credential of the platform enters custody only through its protected issuance.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures direct_custody_rule(managed, admitted)))]
pub fn direct_custody_admitted(managed: bool) -> bool {
    !managed
}
