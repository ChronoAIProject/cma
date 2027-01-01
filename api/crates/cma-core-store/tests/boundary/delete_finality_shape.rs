use cma_core_store::delete_publication::finality_shape::{delete_finality_shape, FinalityShape};

#[test]
fn standalone_delete_finality_preserves_closed_routes() {
    for (kind, fields, fence, expected) in [
        (Some("undispatched"), 1, None, FinalityShape::Undispatched),
        (Some("undispatched"), 2, Some(1), FinalityShape::Refused),
        (Some("offline"), 2, Some(1), FinalityShape::Offline),
        (Some("offline"), 2, Some(i64::MAX), FinalityShape::Offline),
        (Some("offline"), 3, Some(1), FinalityShape::Refused),
        (Some("offline"), 2, Some(0), FinalityShape::Refused),
        (Some("offline"), 2, Some(-1), FinalityShape::Refused),
        (Some("offline"), 2, None, FinalityShape::Refused),
        (None, 2, Some(1), FinalityShape::Provider),
        (Some("Offline"), 2, Some(1), FinalityShape::Provider),
    ] {
        assert_eq!(delete_finality_shape(kind, fields, fence), expected);
    }
}
