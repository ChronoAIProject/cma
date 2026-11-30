//! Indexed fail-closed retirement scan filters for prepared and legacy warm rows.
use crate::store::native_prepared::{RETIREMENT_SETTLED_FIELD, RETIREMENT_SETTLED_VERSION};
use mongodb::bson::{doc, Document};

/// Skip a prepared reservation ONLY when:
/// 1. `retirement_settled` is the exact current scalar BSON 32-bit integer
///    (`RETIREMENT_SETTLED_VERSION`), not missing, wrong-version, array-valued,
///    or another numeric type (`long`, `double`, `decimal`);
/// 2. Top-level `kind`, `state`, and payload `record.payload.state` are scalars
///    (non-array) and `state` agrees with `record.payload.state` on a terminal
///    state (`claimed` or `retired`).
///
/// Every other reservation — active, unmarked legacy history, malformed
/// markers, array-valued projections, or state disagreements — is matched via
/// `IXSCAN` against `store::native_prepared::ensure_indexes` and run through
/// full Rust validation before retirement can proceed.
pub(super) fn retirement_prepared_filter() -> Document {
    doc! {
        "$or": [
            {
                "kind": "reservation",
                RETIREMENT_SETTLED_FIELD: { "$ne": RETIREMENT_SETTLED_VERSION },
            },
            {
                "kind": "reservation",
                RETIREMENT_SETTLED_FIELD: RETIREMENT_SETTLED_VERSION,
                "state": { "$nin": ["claimed", "retired"] },
            },
            {
                "kind": "reservation",
                RETIREMENT_SETTLED_FIELD: RETIREMENT_SETTLED_VERSION,
                "state": "claimed",
                "record.payload.state": { "$ne": "claimed" },
            },
            {
                "kind": "reservation",
                RETIREMENT_SETTLED_FIELD: RETIREMENT_SETTLED_VERSION,
                "state": "retired",
                "record.payload.state": { "$ne": "retired" },
            },
            { "kind": "reservation", RETIREMENT_SETTLED_FIELD: { "$type": "long" } },
            { "kind": "reservation", RETIREMENT_SETTLED_FIELD: { "$type": "double" } },
            { "kind": "reservation", RETIREMENT_SETTLED_FIELD: { "$type": "decimal" } },
            { "kind": "reservation", "kind.0": { "$exists": true } },
            { "kind": "reservation", "retirement_settled.0": { "$exists": true } },
            { "kind": "reservation", "state.0": { "$exists": true } },
            { "kind": "reservation", "record.payload.state.0": { "$exists": true } },
        ],
    }
}

/// Skip a legacy warm sandbox ONLY when:
/// 1. `retirement_settled` is the exact current scalar BSON 32-bit integer
///    (`RETIREMENT_SETTLED_VERSION`), not missing, wrong-version, array-valued,
///    or another numeric type (`long`, `double`, `decimal`);
/// 2. Top-level `state` and payload `record.state` are scalars (non-array) and
///    agree on a terminal state (`claimed` or `retired`).
///
/// Every branch aligns with `store::warm_sandboxes::ensure_indexes`.
pub(super) fn retirement_warm_filter() -> Document {
    doc! {
        "$or": [
            { RETIREMENT_SETTLED_FIELD: { "$ne": RETIREMENT_SETTLED_VERSION } },
            {
                RETIREMENT_SETTLED_FIELD: RETIREMENT_SETTLED_VERSION,
                "state": { "$nin": ["claimed", "retired"] },
            },
            {
                RETIREMENT_SETTLED_FIELD: RETIREMENT_SETTLED_VERSION,
                "state": "claimed",
                "record.state": { "$ne": "claimed" },
            },
            {
                RETIREMENT_SETTLED_FIELD: RETIREMENT_SETTLED_VERSION,
                "state": "retired",
                "record.state": { "$ne": "retired" },
            },
            { RETIREMENT_SETTLED_FIELD: { "$type": "long" } },
            { RETIREMENT_SETTLED_FIELD: { "$type": "double" } },
            { RETIREMENT_SETTLED_FIELD: { "$type": "decimal" } },
            { "retirement_settled.0": { "$exists": true } },
            { "state.0": { "$exists": true } },
            { "record.state.0": { "$exists": true } },
        ],
    }
}
