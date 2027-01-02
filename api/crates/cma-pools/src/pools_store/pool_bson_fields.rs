//! Scalar BSON fields shared by native pool documents.

use mongodb::bson::{doc, Bson, Document};

use super::lane_release_bson_policy::pool_lane_count;
use super::pool_bson_fields_policy::pool_unsigned_bson_field;
pub use super::pool_bson_fields_policy::PoolBsonFieldError;

// formal: blocked — Widen only the BSON integer types the original codec accepts. | mongodb::bson::Bson | Int32 converts exactly and Int64 passes through. | lane_release_bson::lane_bson_distinguishes_missing_optional_values_from_malformed_fields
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

// formal: blocked — Distinguish a missing or null optional integer from a malformed one. | mongodb::bson::Bson | integer_value retains the number and checks the original two BSON widths. | lane_release_bson::lane_bson_distinguishes_missing_optional_values_from_malformed_fields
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

// formal: core — Keep the original refusal field and unsigned value. | pools_store::pool_bson_fields_policy::pool_unsigned_bson_field
pub(super) fn read_u64(raw: &Document, field: &'static str) -> Result<u64, PoolBsonFieldError> {
    pool_unsigned_bson_field(read_i64(raw, field)?, field)
}

// formal: core — Convert the stored count in the verified shard field range. | pools_store::lane_release_bson_policy::pool_lane_count
pub(super) fn read_u16(raw: &Document, field: &'static str) -> Result<u16, PoolBsonFieldError> {
    pool_lane_count(read_i64(raw, field)?, u32::from(u16::MAX))
        .map(|value| value as u16)
        .ok_or(PoolBsonFieldError(field))
}

// formal: core — Retain an absent count and check every present value. | pools_store::lane_release_bson_policy::pool_lane_count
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

// formal: blocked — Distinguish missing, null, string and wrongly typed BSON fields. | mongodb::bson::Bson | Pass through the exact string when present. | lane_release_bson::lane_bson_distinguishes_missing_optional_values_from_malformed_fields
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

// formal: core — Convert a pool counter within the original unsigned 32-bit range. | pools_store::lane_release_bson_policy::pool_lane_count
pub(super) fn read_u32(raw: &Document, field: &'static str) -> Result<u32, PoolBsonFieldError> {
    pool_lane_count(read_i64(raw, field)?, u32::MAX).ok_or(PoolBsonFieldError(field))
}

// formal: core — Keep absence or read the exact nonnegative stored integer. | pools_store::pool_bson_fields_policy::pool_unsigned_bson_field
pub(super) fn read_opt_u64(
    raw: &Document,
    field: &'static str,
) -> Result<Option<u64>, PoolBsonFieldError> {
    read_opt_i64(raw, field)?
        .map(|value| pool_unsigned_bson_field(value, field))
        .transpose()
}

// MongoDB's aggregation $type reports the field's own type, including arrays:
// https://www.mongodb.com/docs/manual/reference/operator/aggregation/type/
// formal: no decision — Render the supplied field and scalar type as an aggregation equality.
pub(super) fn bson_field_has_type(path: &str, kind: &str) -> Document {
    doc! { "$eq": [{ "$type": path }, kind] }
}

// formal: no decision — Render the field's membership in MongoDB's integer types.
pub(super) fn bson_field_is_integer(path: &str) -> Document {
    doc! { "$in": [{ "$type": path }, ["int", "long"]] }
}
