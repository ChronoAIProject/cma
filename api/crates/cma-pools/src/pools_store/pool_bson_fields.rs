//! Scalar BSON fields shared by native pool documents.

use cma_kit_mongo::integer::{signed_value, unsigned_value};
use mongodb::bson::{Bson, Document};

use super::lane_release_bson_policy::pool_lane_count;

/// The first field that could not be encoded or decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolBsonFieldError(pub &'static str);

// formal: core — Preserve the requested invalid field for a sequence that cannot fit. | cma_kit_mongo::integer::signed_value
pub(super) fn signed_u64(value: u64, field: &'static str) -> Result<i64, PoolBsonFieldError> {
    signed_value(value).ok_or(PoolBsonFieldError(field))
}

// formal: blocked — Widen only the BSON integer types the original codec accepts. | mongodb::bson::Bson | Int32 converts exactly and Int64 passes through. | cma store::warm_pools_v2::documents::lane_release_codec_tests::lane_release_codec_keeps_candidate_order_and_legacy_defaults
fn integer_value(value: Option<&Bson>) -> Option<i64> {
    match value {
        Some(Bson::Int32(value)) => Some(i64::from(*value)),
        Some(Bson::Int64(value)) => Some(*value),
        _ => None,
    }
}

// formal: no decision — Look up the named BSON field and retain its name on refusal.
pub(super) fn read_i64(raw: &Document, field: &'static str) -> Result<i64, PoolBsonFieldError> {
    integer_value(raw.get(field)).ok_or(PoolBsonFieldError(field))
}

// formal: blocked — Distinguish a missing or null optional integer from a malformed one. | mongodb::bson::Bson | integer_value retains the number and checks the original two BSON widths. | cma store::warm_pools_v2::documents::lane_release_codec_tests::lane_release_codec_keeps_candidate_order_and_legacy_defaults
pub(super) fn read_opt_i64(
    raw: &Document,
    field: &'static str,
) -> Result<Option<i64>, PoolBsonFieldError> {
    match raw.get(field) {
        None | Some(Bson::Null) => Ok(None),
        value => integer_value(value)
            .map(Some)
            .ok_or(PoolBsonFieldError(field)),
    }
}

// formal: core — Keep the original refusal field and unsigned value. | cma_kit_mongo::integer::unsigned_value
pub(super) fn read_u64(raw: &Document, field: &'static str) -> Result<u64, PoolBsonFieldError> {
    unsigned_value(read_i64(raw, field)?).ok_or(PoolBsonFieldError(field))
}

// formal: core — Convert the stored count in the verified shard field range. | pool_lane_count
pub(super) fn read_u16(raw: &Document, field: &'static str) -> Result<u16, PoolBsonFieldError> {
    pool_lane_count(read_i64(raw, field)?, u32::from(u16::MAX))
        .map(|value| value as u16)
        .ok_or(PoolBsonFieldError(field))
}

// formal: core — Retain an absent count and check every present value. | pool_lane_count
pub(super) fn read_opt_u32(
    raw: &Document,
    field: &'static str,
) -> Result<Option<u32>, PoolBsonFieldError> {
    read_opt_i64(raw, field)?
        .map(|value| pool_lane_count(value, u32::MAX).ok_or(PoolBsonFieldError(field)))
        .transpose()
}

// formal: no decision — Read the named field using the existing BSON string lookup.
pub(super) fn read_str<'a>(
    raw: &'a Document,
    field: &'static str,
) -> Result<&'a str, PoolBsonFieldError> {
    raw.get_str(field).map_err(|_| PoolBsonFieldError(field))
}

// formal: blocked — Distinguish missing, null, string and wrongly typed BSON fields. | mongodb::bson::Bson | Pass through the exact string when present. | cma store::warm_pools_v2::documents::lane_release_codec_tests::lane_release_codec_keeps_candidate_order_and_legacy_defaults
pub(super) fn read_opt_str(
    raw: &Document,
    field: &'static str,
) -> Result<Option<String>, PoolBsonFieldError> {
    match raw.get(field) {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::String(value)) => Ok(Some(value.clone())),
        _ => Err(PoolBsonFieldError(field)),
    }
}

// formal: core — Convert a pool counter within the original unsigned 32-bit range. | pool_lane_count
pub(super) fn read_u32(raw: &Document, field: &'static str) -> Result<u32, PoolBsonFieldError> {
    pool_lane_count(read_i64(raw, field)?, u32::MAX).ok_or(PoolBsonFieldError(field))
}

// formal: core — Keep absence or read the exact nonnegative stored integer. | cma_kit_mongo::integer::unsigned_value
pub(super) fn read_opt_u64(
    raw: &Document,
    field: &'static str,
) -> Result<Option<u64>, PoolBsonFieldError> {
    read_opt_i64(raw, field)?
        .map(|value| unsigned_value(value).ok_or(PoolBsonFieldError(field)))
        .transpose()
}
