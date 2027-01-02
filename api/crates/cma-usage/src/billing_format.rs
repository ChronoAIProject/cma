use crate::billing_authority::{AuthorityError, AuthorityObservation, BillingEpoch, BillingMode};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("billing_format_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const STATE_ID: &str = "billing-authority-state-v1";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const FLOOR_ID: &str = "billing-authority-floor-v1";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const PROTOCOL: &str = "billing-authority-v1";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const VERSION: i64 = 2;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BillingAuthorityRow<'a> {
    pub fields: usize,
    pub id: Option<&'a str>,
    pub version: Option<i64>,
    pub protocol: Option<&'a str>,
    pub minimum_reader: Option<i64>,
    pub revision: Option<i64>,
    pub epoch: Option<i64>,
    pub mode: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures billing_floor_rule(row, result)))]
pub fn floor_admits(row: &BillingAuthorityRow<'_>) -> bool {
    row.fields == 4
        && matches!(row.id, Some(id) if id == FLOOR_ID)
        && matches!(row.protocol, Some(protocol) if protocol == PROTOCOL)
        && row.version == Some(VERSION)
        && row.minimum_reader == Some(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures billing_state_rule(row, result)))]
pub fn state_from_row(row: &BillingAuthorityRow<'_>) -> Result<AuthorityObservation, AuthorityError> {
    if row.fields != 6
        || !matches!(row.id, Some(id) if id == STATE_ID)
        || !matches!(row.protocol, Some(protocol) if protocol == PROTOCOL)
        || row.version != Some(VERSION)
        || !matches!(row.revision, Some(revision) if revision > 0)
    {
        return Err(AuthorityError::Malformed);
    }
    let Some(epoch) = row.epoch else {
        return Err(AuthorityError::Malformed);
    };
    let epoch = BillingEpoch::try_from(epoch)?;
    let mode = match row.mode {
        Some(name) if name == "legacy" => BillingMode::Legacy,
        Some(name) if name == "nyxid" => BillingMode::External,
        _ => return Err(AuthorityError::Malformed),
    };
    Ok(AuthorityObservation::Retained { epoch, mode })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures billing_pair_rule(rows@, result)))]
pub fn observe_pair(rows: &[BillingAuthorityRow<'_>]) -> Result<AuthorityObservation, AuthorityError> {
    if rows.is_empty() {
        return Ok(AuthorityObservation::Absent);
    }
    if rows.len() != 2 {
        return Err(AuthorityError::Malformed);
    }
    if floor_admits(&rows[0]) {
        state_from_row(&rows[1])
    } else if floor_admits(&rows[1]) {
        state_from_row(&rows[0])
    } else {
        Err(AuthorityError::Malformed)
    }
}
