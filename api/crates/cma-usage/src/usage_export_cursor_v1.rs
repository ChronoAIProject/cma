use serde::{Deserialize, Serialize};

// Retained v1 diagnostics. Fresh remote cursors have no v1 snapshot and are not stored.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredCursorV1 {
    stream_id: String,
    contiguous_sequence: String,
    validated_sequence: String,
    highest_sequence: String,
    head_digest: Option<String>,
    missing_ranges: Vec<MissingRange>,
    snapshot: String,
    next_cursor: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MissingRange {
    from: String,
    through: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_delivery_cursor_preserves_strict_v1_wire_shape() {
        let retained = serde_json::json!({
            "stream_id": "stream",
            "contiguous_sequence": "1",
            "validated_sequence": "1",
            "highest_sequence": "3",
            "head_digest": null,
            "missing_ranges": [{"from": "2", "through": "2"}],
            "snapshot": "previous-server-observation",
            "next_cursor": "previous-page",
        });
        let cursor: StoredCursorV1 = serde_json::from_value(retained.clone()).unwrap();
        assert_eq!(serde_json::to_value(cursor).unwrap(), retained);

        let mut no_snapshot = retained.clone();
        no_snapshot.as_object_mut().unwrap().remove("snapshot");
        assert!(serde_json::from_value::<StoredCursorV1>(no_snapshot).is_err());

        let mut unknown_range_field = retained;
        unknown_range_field["missing_ranges"][0]["extra"] = 0.into();
        assert!(serde_json::from_value::<StoredCursorV1>(unknown_range_field).is_err());
    }
}
