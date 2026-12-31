use std::time::SystemTime;

use layer2_core::OperationClaim;
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Bson, DateTime, Document};

use super::rules::{claim_selector, ClaimScope, ClaimSelection, ClaimSelectorRequest};

// formal: no decision — Borrow the three original compound key components from the operation claim.
pub(super) fn claim_scope(claim: &OperationClaim) -> ClaimScope<'_> {
    ClaimScope {
        subject: claim.subject().as_str(),
        operation: claim.operation(),
        key: claim.key(),
    }
}

// formal: no decision — Encode the supplied compound key in its historical field order.
pub(super) fn encode_scope(scope: ClaimScope<'_>) -> Bson {
    Bson::Document(doc! {
        "subject": scope.subject,
        "operation": scope.operation,
        "key": scope.key,
    })
}

// formal: core — Read only the original compound operation key at the persisted schema. | MongoDB BSON | claim_selector supplies the exact identity and schema fields. | operation_claims::rules::claim_selector
pub(super) fn id_filter(claim: &OperationClaim) -> Document {
    render_selector(claim, ClaimSelectorRequest::Held)
}

// formal: core — Delete only a completed row whose retention ended at the observed time. | MongoDB BSON | claim_selector fixes the exact identity, binData check and inclusive deadline. | operation_claims::rules::claim_selector
pub(super) fn expired_filter(claim: &OperationClaim, now: SystemTime) -> Document {
    render_selector(
        claim,
        ClaimSelectorRequest::Expire {
            now: DateTime::from_system_time(now),
        },
    )
}

// formal: core — Fence only the matching unfinished fingerprint with no live lease. | MongoDB BSON | claim_selector fixes all recovery predicates and the observed time. | operation_claims::rules::claim_selector
pub(super) fn recovery_filter(claim: &OperationClaim, now: SystemTime) -> Document {
    render_selector(
        claim,
        ClaimSelectorRequest::Recover {
            fingerprint: claim.fingerprint(),
            now: DateTime::from_system_time(now),
        },
    )
}

// formal: core — Encode the selected read, expiry or recovery filter without changing its BSON fields. | MongoDB BSON | claim_selector supplies the selected case and all filter operands. | operation_claims::rules::claim_selector
fn render_selector(
    claim: &OperationClaim,
    request: ClaimSelectorRequest<'_, DateTime>,
) -> Document {
    let selection = claim_selector(claim_scope(claim), request);
    let mut filter = doc! {
        selection.scope_path: encode_scope(selection.scope),
        selection.schema_path: selection.schema,
    };
    match selection.predicate {
        ClaimSelection::Held => {}
        ClaimSelection::Expire {
            outcome_path,
            outcome_type,
            expiry_path,
            before_or_at,
            now,
        } => {
            filter.insert(outcome_path, doc! {"$type": outcome_type});
            filter.insert(expiry_path, doc! {before_or_at: now});
        }
        ClaimSelection::Recover {
            fingerprint_path,
            fingerprint,
            outcome_path,
            recovery_path,
            lease_path,
            before_or_at,
            now,
        } => {
            filter.insert(fingerprint_path, binary(fingerprint.to_vec()));
            filter.insert(outcome_path, Bson::Null);
            filter.insert(recovery_path, doc! {"$ne": true});
            filter.insert(
                "$or",
                vec![
                    doc! {lease_path: {"$exists": false}},
                    doc! {lease_path: Bson::Null},
                    doc! {lease_path: {before_or_at: now}},
                ],
            );
        }
    }
    filter
}

// formal: no decision — Use the BSON generic binary subtype with all supplied bytes.
pub(super) fn binary(bytes: Vec<u8>) -> Binary {
    Binary {
        subtype: BinarySubtype::Generic,
        bytes,
    }
}
