//! The bounded aggregation query for an owner's Profile summaries.

use mongodb::bson::{doc, Document};

use layer2_core::profiles::store::ProfilePageRequest;
use layer2_core::SubjectId;

pub(in crate::store) struct ProfileSummaryQuery {
    pub pipeline: Vec<Document>,
    pub batch_size: u32,
}

pub(in crate::store) fn profile_summary_query(
    revisions: &str,
    owner: &SubjectId,
    page: &ProfilePageRequest,
) -> ProfileSummaryQuery {
    let mut filter = doc! { "owner": owner.as_str(), "record.internal": { "$ne": true } };
    if let Some(cursor) = &page.cursor {
        filter.insert("_id", doc! { "$gt": cursor });
    }
    let pipeline = vec![
        doc! { "$match": filter },
        doc! { "$sort": { "_id": 1 } },
        doc! { "$limit": i64::from(page.limit) + 1 },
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
        batch_size: 3 * (u32::from(page.limit) + 1),
    }
}
