//! Scheduling metadata stays outside the immutable command record. A worker
//! must acquire it before provider IO and match it again on either outcome.
use layer2_core::ids::SandboxCommandId;
use mongodb::bson::{doc, Document};

pub mod rules;

use rules::{
    held_preparation, preparation_available, preparation_claim, preparation_lease,
    preparation_release, PreparationAuthority, PreparationAvailability,
};

// formal: core — Render the checked queued and due alternatives on MongoDB server time. | BSON query | Keep the inclusive expiry boundary. | sandbox_control_storage::preparation::rules::preparation_available
pub fn available() -> Document {
    availability_filter(preparation_available())
}

// formal: no decision — Encode the supplied availability plan as a BSON document.
fn availability_filter(plan: PreparationAvailability) -> Document {
    let (queued, required) = plan.queued;
    let (preparation, exists, missing) = plan.missing;
    let (expr, at_or_before, expiry, now) = plan.expiry;
    doc! {
        queued: required,
        (plan.either): [
            { preparation: { exists: missing } },
            { expr: { at_or_before: [expiry, now] } },
        ],
    }
}

// formal: core — Bind the original command and first revision to the checked acquisition predicate. | BSON query | Retain the exact server-time alternatives. | sandbox_control_storage::preparation::rules::preparation_claim
pub fn claim_filter(id: &SandboxCommandId) -> Document {
    let plan = preparation_claim(id.as_str());
    let mut filter = availability_filter(plan.available);
    filter.insert(plan.command.0, plan.command.1);
    filter.insert(plan.revision.0, plan.revision.1);
    filter
}

// formal: core — Remove just the preparation field from the matched holder. | BSON update | Keep the exact unset operator and value. | sandbox_control_storage::preparation::rules::preparation_release
pub fn release_update() -> Document {
    let (unset, preparation, value) = preparation_release();
    doc! { unset: { preparation: value } }
}

// formal: core — Render the checked literal attempt and server-time lease update. | BSON update pipeline | Keep the original millisecond duration and store the attempt as data. | sandbox_control_storage::preparation::rules::preparation_lease
pub fn lease(attempt: &str) -> Vec<Document> {
    let plan = preparation_lease(attempt);
    let (attempt, literal, holder) = plan.attempt;
    let (until, add, now, duration) = plan.expiry;
    vec![doc! { (plan.set): { (plan.preparation): {
        attempt: { literal: holder },
        until: { add: [now, duration] },
    } } }]
}

// formal: core — Bind the exact queued revision and optional preparation attempt. | BSON query | Emit the selected unreserved or live-holder predicate. | sandbox_control_storage::preparation::rules::held_preparation
pub fn held(id: &SandboxCommandId, attempt: Option<&str>) -> Document {
    let plan = held_preparation(id.as_str(), attempt);
    let mut filter = doc! {
        (plan.id_field): plan.command_id,
        (plan.revision_field): plan.revision,
        (plan.queued_field): plan.queued,
    };
    match plan.authority {
        PreparationAuthority::LiveAttempt(attempt) => {
            let (expr, after, expiry, now) = plan.expiry;
            filter.insert(plan.attempt_field, attempt);
            filter.insert(expr, doc! { after: [expiry, now] });
        }
        PreparationAuthority::Unreserved => {
            let (preparation, exists, missing) = plan.missing;
            filter.insert(preparation, doc! { exists: missing });
        }
    }
    filter
}

#[cfg(test)]
#[test]
fn preparation_preserves_server_time_and_attempt_binding() {
    let command = SandboxCommandId("command-a".into());
    assert_eq!(
        available(),
        doc! {
            "queued": true,
            "$or": [
                {"preparation": {"$exists": false}},
                {"$expr": {"$lte": ["$preparation.until", "$$NOW"]}},
            ],
        },
    );
    assert_eq!(
        lease("$worker"),
        vec![doc! {"$set": {"preparation": {
            "attempt": {"$literal": "$worker"},
            "until": {"$add": ["$$NOW", 15_000_i64]},
        }}}],
    );
    assert_eq!(
        held(&command, Some("$worker")),
        doc! {
            "_id": "command-a", "revision": 1_i64, "queued": true,
            "preparation.attempt": "$worker",
            "$expr": {"$gt": ["$preparation.until", "$$NOW"]},
        },
    );
    assert_eq!(
        held(&command, None),
        doc! {
            "_id": "command-a", "revision": 1_i64, "queued": true,
            "preparation": {"$exists": false},
        },
    );
}
