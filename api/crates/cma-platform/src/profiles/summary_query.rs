//! The bounded aggregation query for an owner's Profile summaries.

use mongodb::bson::{doc, Document};

use super::store::ProfilePageRequest;
use cma_types::SubjectId;

use crate::rules::profile_summary_scan_bounds;

pub struct ProfileSummaryQuery {
    pub pipeline: Vec<Document>,
    pub batch_size: u32,
}

// formal: core — Render the verified lookahead and batch size into the MongoDB BSON query. | rules::profile_summary_scan_bounds
pub fn profile_summary_query(
    revisions: &str,
    owner: &SubjectId,
    page: &ProfilePageRequest,
) -> ProfileSummaryQuery {
    let (source_limit, batch_size) = profile_summary_scan_bounds(page.limit);
    let mut filter = doc! { "owner": owner.as_str(), "record.internal": { "$ne": true } };
    if let Some(cursor) = &page.cursor {
        filter.insert("_id", doc! { "$gt": cursor });
    }
    let pipeline = vec![
        doc! { "$match": filter },
        doc! { "$sort": { "_id": 1 } },
        doc! { "$limit": source_limit },
        doc! { "$replaceWith": { "profile": "$$ROOT" } },
        doc! { "$lookup": {
            "from": revisions,
            // Use query equality, as the original revision find does: an
            // array-valued foreign key must still match and fail source validation.
            "localField": "profile._id",
            "foreignField": "profile_id",
            "pipeline": [
                { "$sort": { "revision": -1 } },
                // Retain the existing latest-read lookahead integrity check.
                { "$limit": 2 },
                { "$replaceWith": { "source": "$$ROOT", "publication": true } },
            ],
            "as": "revisions",
        } },
        // Return source documents separately: joining large draft/revision
        // payloads into a single result could exceed Mongo's document limit.
        doc! { "$project": { "rows": { "$concatArrays": [
            [{ "source": "$profile", "publication": false }], "$revisions",
        ] } } },
        doc! { "$unwind": "$rows" },
        doc! { "$replaceWith": "$rows" },
    ];
    ProfileSummaryQuery {
        pipeline,
        batch_size,
    }
}
