//! Shared discovery predicates for scheduling and durable telemetry.
use layer2_core::trigger_domain::LaunchReviewPlace;
use mongodb::bson::{doc, Bson, Document};

// formal: blocked — MongoDB BSON encodes the recovery filter and the optional strict cursor. | message_review_cases::the_filter_names_only_unclear_messages_and_walks_on
pub fn unclear_message_filter(after: Option<&LaunchReviewPlace>) -> Document {
    // A place names a time and an identity. A Launch whose keys are no text
    // has none. The lease sorts between the two, so it has to be the same for
    // all: a waiting Launch holds none, and a list with a null is not none.
    let text = doc! { "$type": "string", "$not": { "$type": "array" } };
    let mut ready_at = text.clone();
    let mut filter = doc! {
        "blocked_reason": { "type": "recovery_required" },
        "blocked_reason.type": "recovery_required",
        "work_step": { "$in": ["deliver_first_message", "wait_for_first_message"] },
        "work_lease_expires_at": { "$eq": Bson::Null, "$not": { "$type": "array" } },
        "owner": text.clone(),
        "_id": text,
    };
    if let Some(after) = after {
        ready_at.insert("$gte", &after.ready_at);
        filter.insert(
            "$or",
            [
                doc! { "work_ready_at": { "$gt": &after.ready_at } },
                doc! { "_id": { "$gt": after.id.as_str() } },
            ],
        );
    }
    filter.insert("work_ready_at", ready_at);
    filter
}

// formal: no decision — Build the fixed MongoDB filter with the supplied timestamp.
pub fn filter(now: &str) -> Document {
    doc! {
        "work_step": { "$ne": "none" },
        "work_ready_at": { "$lte": now },
        "$and": [
            {
                "$or": [
                    { "blocked_reason": Bson::Null },
                    {
                        "blocked_reason.type": {
                            "$in": [
                                "connection_required",
                                "orchestration_paused",
                                "sandbox_paused_reviving",
                            ],
                        },
                    },
                ],
            },
            {
                "$or": [
                    { "work_lease_expires_at": Bson::Null },
                    { "work_lease_expires_at": { "$lte": now } },
                ],
            },
        ],
    }
}
