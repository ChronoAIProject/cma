use mongodb::bson::{doc, Bson, DateTime, Document};

pub(super) fn recorded_range_bound(millis: i64, audit: bool) -> Document {
    // Descending _id puts MinKey after all string IDs at this timestamp:
    // inclusive min excludes that millisecond, exclusive max includes it.
    let mut bound = doc! {"recorded_at":DateTime::from_millis(millis),"_id":Bson::MinKey};
    if audit {
        bound.insert("record.action", Bson::MaxKey);
    }
    bound
}

pub(super) fn recorded_range_start(
    boundary: Option<(DateTime, &str)>,
    before: Option<i64>,
    audit: bool,
) -> Option<Document> {
    match boundary {
        Some((at, id)) if before.is_none_or(|before| at.timestamp_millis() < before) => {
            let mut start = doc! {"recorded_at":at,"_id":id};
            if audit {
                // The trailing ascending action key seeks beyond the cursor row.
                start.insert("record.action", Bson::MaxKey);
            }
            Some(start)
        }
        _ => before.map(|before| recorded_range_bound(before, audit)),
    }
}
