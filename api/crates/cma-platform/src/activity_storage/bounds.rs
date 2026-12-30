use mongodb::bson::{doc, Bson, DateTime, Document};

// formal: core — Render the planned timestamp and audit key using the compound index's BSON sentinels. | rules::activity_range_bound
pub fn recorded_range_bound(millis: i64, audit: bool) -> Document {
    let fields = crate::rules::activity_range_bound(millis, audit);
    // Descending _id puts MinKey after all string IDs at this timestamp:
    // inclusive min excludes that millisecond, exclusive max includes it.
    let mut bound = doc! {"recorded_at":DateTime::from_millis(fields.millis),"_id":Bson::MinKey};
    if fields.append_action_max {
        bound.insert("record.action", Bson::MaxKey);
    }
    bound
}

pub fn recorded_range_start(
    boundary: Option<(DateTime, &str)>,
    before: Option<i64>,
    audit: bool,
) -> Option<Document> {
    use crate::rules::{activity_range_start, RangeStart};
    match activity_range_start(boundary.map(|(at, _)| at.timestamp_millis()), before) {
        RangeStart::Cursor => {
            let (at, id) = boundary.expect("cursor selected only when present");
            let mut start = doc! {"recorded_at":at,"_id":id};
            if audit {
                // The trailing ascending action key seeks beyond the cursor row.
                start.insert("record.action", Bson::MaxKey);
            }
            Some(start)
        }
        RangeStart::Before(before) => Some(recorded_range_bound(before, audit)),
        RangeStart::Unbounded => None,
    }
}
