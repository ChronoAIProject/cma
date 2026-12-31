//! Discover retiring parents without holding up a whole page on a damaged lease.
use layer2_core::agent_ownership::{ScopedCursor, WorkScope};
use layer2_core::sandbox::store::{SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::{SandboxId, SubjectId};
use mongodb::{
    bson::{doc, Bson, Document},
    Collection,
};

pub mod rules;
use rules::{
    retirement_page_checkpoint, retirement_page_key, retirement_page_mode, retirement_query,
    RetirementPageKey, RetirementPageMode, RetirementTerm,
};

#[derive(serde::Deserialize)]
pub struct SealedRetirement {
    #[serde(rename = "_id")]
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub shard_id: u16,
    pub needs_operator_seal: bool,
    pub op_lease: layer2_core::sandbox::lifecycle::ActiveOpLease,
}

#[derive(Default)]
pub struct RetirementPage {
    pub rows: Vec<SealedRetirement>,
    pub next: Option<ScopedCursor<SandboxId>>,
}

// formal: no decision — Write the terms in the words of MongoDB. The two comparisons with the lease share one `$expr`.
fn add_retirement_terms(filter: &mut Document, terms: &[RetirementTerm]) {
    let mut same = Vec::new();
    let lease = |field: &str| {
        doc! { "$eq": [
            format!("$operator_retirement_admission.{field}"),
            format!("$op_lease.{field}"),
        ] }
    };
    for term in terms {
        match term {
            RetirementTerm::Status(name) => filter.insert("status", *name),
            RetirementTerm::LeaseKind(name) => filter.insert("op_lease.op_kind", *name),
            RetirementTerm::SealHasReceipt => {
                filter.insert("retirement_seal.receipt", doc! { "$type": "object" })
            }
            RetirementTerm::SealMissing => {
                filter.insert("retirement_seal", doc! { "$exists": false })
            }
            RetirementTerm::OperatorIdIsText => filter.insert(
                "operator_retirement_admission.op_id",
                doc! { "$type": "string" },
            ),
            RetirementTerm::OperatorFenceIsInteger => filter.insert(
                "operator_retirement_admission.op_fence",
                doc! { "$type": ["int", "long"] },
            ),
            RetirementTerm::OperatorIdIsLeaseId => {
                same.push(lease("op_id"));
                None
            }
            RetirementTerm::OperatorFenceIsLeaseFence => {
                same.push(lease("op_fence"));
                None
            }
        };
    }
    if !same.is_empty() {
        filter.insert("$expr", doc! { "$and": same });
    }
}

// formal: core — Select a retiring Sandbox by its seal or by the exact admission of the operator. | BSON query | Write the proved terms in their original order. | sealed_retirement_discovery::rules::retirement_query
pub fn due_retirement_filter() -> Document {
    let query = retirement_query();
    let (mut filter, mut sealed, mut operator) = (doc! {}, doc! {}, doc! {});
    add_retirement_terms(&mut filter, &[query.status]);
    add_retirement_terms(&mut sealed, &[query.sealed]);
    add_retirement_terms(&mut operator, &query.operator);
    filter.insert("$or", [sealed, operator]);
    filter
}

// formal: core — Read the four fields of a candidate and whether its seal is still missing. | BSON projection | Compare the BSON type of the seal with the proved name. | sealed_retirement_discovery::rules::retirement_query
pub fn retirement_projection() -> Document {
    doc! { "_id": 1, "owner": 1, "shard_id": 1, "op_lease": 1,
        "needs_operator_seal": { "$eq": [{ "$type": "$retirement_seal" }, retirement_query().unsealed_type] },
    }
}

// formal: core — Discover sealed or exactly bound operator retirements. | BSON query and MongoDB cursor | Pass the proved query to the shared scoped retirement read. Also decided by sealed_retirement_discovery::rules::retirement_query. | sealed_retirement_discovery::rules::retirement_page_mode
pub async fn due_sealed_retirements(
    rows: &Collection<Document>,
    scope: &WorkScope<'_>,
    after: Option<&ScopedCursor<SandboxId>>,
    limit: u16,
    exclude_quarantined: fn(Document) -> Document,
    log_held_document: fn(&str, Option<&Bson>),
) -> Result<RetirementPage, SandboxStoreError> {
    retirement_page(
        rows,
        scope,
        after,
        limit,
        due_retirement_filter(),
        exclude_quarantined,
        log_held_document,
    )
    .await
}

// formal: core — Page the current placement and advance after the last scanned row. | MongoDB cursor and BSON decoding | Keep placement validation, query order and scanned position across malformed retirement leases. Also decided by cma_sandbox_domain::placement::WorkScope::accepts_cursor, sealed_retirement_discovery::rules::retirement_page_key, sealed_retirement_discovery::rules::retirement_page_checkpoint, sealed_retirement_discovery::rules::retirement_query. | sealed_retirement_discovery::rules::retirement_page_mode
pub async fn retirement_page(
    rows: &Collection<Document>,
    scope: &WorkScope<'_>,
    after: Option<&ScopedCursor<SandboxId>>,
    limit: u16,
    mut filter: Document,
    exclude_quarantined: fn(Document) -> Document,
    log_held_document: fn(&str, Option<&Bson>),
) -> Result<RetirementPage, SandboxStoreError> {
    let cursor_current = after.is_none_or(|cursor| scope.accepts_cursor(cursor));
    match retirement_page_mode(
        limit,
        MAX_PAGE_SIZE,
        cursor_current,
        scope.buckets.is_empty(),
    ) {
        RetirementPageMode::Invalid => return Err(SandboxStoreError::InvalidPage),
        RetirementPageMode::Empty => return Ok(RetirementPage::default()),
        RetirementPageMode::Scan => {}
    }

    let id_filter = match retirement_page_key(after.map(|cursor| cursor.after.as_str())) {
        RetirementPageKey::StringId => doc! { "$type": "string" },
        RetirementPageKey::After(id) => doc! { "$gt": id },
    };
    filter.extend(doc! {
        "_id": id_filter,
        "shard_id": { "$in": scope.buckets.iter().copied().map(i32::from).collect::<Vec<_>>() },
    });
    add_retirement_terms(&mut filter, &[retirement_query().lease_kind]);
    let mut cursor = rows
        .clone_with_type::<SealedRetirement>()
        .find(exclude_quarantined(filter))
        .projection(retirement_projection())
        .sort(doc! { "_id": 1 })
        .limit(i64::from(limit))
        .await
        .map_err(discovery_unavailable)?;
    let mut page = RetirementPage::default();
    for position in 1..=limit {
        if !cursor.advance().await.map_err(discovery_unavailable)? {
            break;
        }
        // Advance on the scanned page even if its last lease cannot be decoded.
        if retirement_page_checkpoint(position, limit) {
            page.next = cursor.current().get_str("_id").ok().map(|id| ScopedCursor {
                placement_revision: scope.placement_revision,
                after: SandboxId(id.to_owned()),
            });
        }
        match cursor.deserialize_current() {
            Ok(candidate) => page.rows.push(candidate),
            Err(_) => {
                let id = cursor.current().get_str("_id").ok().map(Bson::from);
                log_held_document("sandboxes", id.as_ref());
            }
        }
    }
    Ok(page)
}

// formal: no decision — Render the MongoDB driver error in the existing Unavailable variant.
fn discovery_unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
