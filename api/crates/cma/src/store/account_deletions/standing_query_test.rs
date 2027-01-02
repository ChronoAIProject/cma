use super::{retirement_erasing_lookup, subject_erasing_filter};
use layer2_core::{account_deletion::subject_hash, SubjectId};
use mongodb::bson::doc;

#[test]
fn the_lookup_uses_the_same_erasing_filters_as_the_standing_read() {
    let subject = SubjectId::new("requested-subject");
    let expected = doc! {
        "subject_hash": subject_hash(&subject),
        "$or": [
            {"active_subject_hash": {"$exists": true}},
            {"status": {"$ne": "completed"}},
            {"status": {"$type": "array"}},
        ],
    };
    assert_eq!(subject_erasing_filter(&subject), expected);
    assert_eq!(
        retirement_erasing_lookup(&subject),
        doc! {"$lookup": {
            "from": "account_deletions",
            "pipeline": [
                {"$match": expected},
                {"$project": {"_id": 1}},
                {"$limit": 1_i64},
            ],
            "as": "account_deletions",
        }},
    );
}
