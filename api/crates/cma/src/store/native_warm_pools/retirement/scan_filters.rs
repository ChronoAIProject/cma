//! Indexed fail-closed retirement scan filters for prepared and legacy warm rows.
use mongodb::bson::{doc, Document};

/// Exclude settled terminal prepared reservations only when:
/// 1. Top-level `kind`, `state`, and payload `record.payload.state` are scalars
///    (non-array) agreeing on `claimed` or `retired`;
/// 2. `claimed` rows carry scalar non-empty `record.ownership.owner` and
///    `record.ownership.operation_id`;
/// 3. `retired` rows carry no `record.ownership` object and either have no
///    `record.payload.home` or have scalar `record.payload.home.released == true`.
///
/// Every branch aligns with a compound or partial index in
/// `store::native_prepared::ensure_indexes`, so valid terminal histories are
/// skipped via `IXSCAN` while active, missing, disagreeing, array-valued,
/// unowned-claimed, or unreleased-retired rows are read and fail closed.
pub(super) fn retirement_prepared_filter() -> Document {
    doc! {
        "$or": [
            { "kind": "reservation", "state": { "$nin": ["claimed", "retired"] } },
            { "kind": "reservation", "kind.0": { "$exists": true } },
            { "kind": "reservation", "state.0": { "$exists": true } },
            { "kind": "reservation", "record.payload.state.0": { "$exists": true } },
            { "kind": "reservation", "record.payload.home.released.0": { "$exists": true } },
            { "kind": "reservation", "record.ownership.owner.0": { "$exists": true } },
            { "kind": "reservation", "record.ownership.operation_id.0": { "$exists": true } },
            { "kind": "reservation", "state": "claimed", "record.payload.state": { "$ne": "claimed" } },
            {
                "kind": "reservation",
                "state": "claimed",
                "record.payload.state": "claimed",
                "record.ownership.operation_id": { "$not": { "$gt": "" } },
            },
            {
                "kind": "reservation",
                "state": "claimed",
                "record.payload.state": "claimed",
                "record.ownership.owner": { "$not": { "$gt": "" } },
            },
            { "kind": "reservation", "state": "retired", "record.payload.state": { "$ne": "retired" } },
            {
                "kind": "reservation",
                "state": "retired",
                "record.ownership": { "$type": "object" },
            },
            {
                "kind": "reservation",
                "state": "retired",
                "record.payload.home": { "$exists": true },
                "record.payload.home.released": { "$ne": true },
            },
        ],
    }
}

/// Exclude settled terminal legacy warm sandboxes only when:
/// 1. Top-level `state` and payload `record.state` are scalars (non-array)
///    agreeing on `claimed` or `retired`;
/// 2. `retired` rows either have no `record.home` or have scalar
///    `record.home.released == true`.
///
/// Every branch aligns with a compound or partial index in
/// `store::warm_sandboxes::ensure_indexes`.
pub(super) fn retirement_warm_filter() -> Document {
    doc! {
        "$or": [
            { "state": { "$nin": ["claimed", "retired"] } },
            { "state.0": { "$exists": true } },
            { "record.state.0": { "$exists": true } },
            { "record.home.released.0": { "$exists": true } },
            { "state": "claimed", "record.state": { "$ne": "claimed" } },
            { "state": "retired", "record.state": { "$ne": "retired" } },
            {
                "state": "retired",
                "record.home": { "$exists": true },
                "record.home.released": { "$ne": true },
            },
        ],
    }
}
