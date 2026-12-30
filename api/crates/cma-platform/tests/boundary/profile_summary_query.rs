use cma_platform::profiles::store::ProfilePageRequest;
use cma_platform::profiles::summary_query::profile_summary_query;
use cma_types::SubjectId;
use mongodb::bson::doc;

#[test]
fn profile_summary_query_preserves_owner_cursor_and_lookahead() {
    let owner = SubjectId::new("owner-a");
    let planned = profile_summary_query(
        "agent_revisions",
        &owner,
        &ProfilePageRequest {
            limit: 200,
            cursor: Some("agent-020".into()),
        },
    );
    assert_eq!(planned.batch_size, 603);
    assert_eq!(
        planned.pipeline,
        vec![
            doc! { "$match": {
                "owner": "owner-a",
                "record.internal": { "$ne": true },
                "_id": { "$gt": "agent-020" },
            } },
            doc! { "$sort": { "_id": 1 } },
            doc! { "$limit": 201_i64 },
            doc! { "$replaceWith": { "profile": "$$ROOT" } },
            doc! { "$lookup": {
                "from": "agent_revisions",
                "localField": "profile._id",
                "foreignField": "profile_id",
                "pipeline": [
                    { "$sort": { "revision": -1 } },
                    { "$limit": 2 },
                    { "$replaceWith": { "source": "$$ROOT", "publication": true } },
                ],
                "as": "revisions",
            } },
            doc! { "$project": { "rows": { "$concatArrays": [
                [{ "source": "$profile", "publication": false }], "$revisions",
            ] } } },
            doc! { "$unwind": "$rows" },
            doc! { "$replaceWith": "$rows" },
        ]
    );

    let first = profile_summary_query(
        "agent_revisions",
        &owner,
        &ProfilePageRequest {
            limit: 1,
            cursor: None,
        },
    );
    assert_eq!(first.batch_size, 6);
    assert_eq!(
        first.pipeline[0],
        doc! { "$match": { "owner": "owner-a", "record.internal": { "$ne": true } } }
    );
    assert_eq!(first.pipeline[2], doc! { "$limit": 2_i64 });
}
