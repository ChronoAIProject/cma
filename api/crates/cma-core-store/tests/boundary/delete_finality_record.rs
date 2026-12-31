use cma_core_store::delete_publication::{
    finality_record::stored_delete_finality_shape, finality_shape::FinalityShape,
};
use mongodb::bson::doc;

#[test]
fn stored_delete_finality_requires_the_original_bson_shape() {
    for (proof, expected) in [
        (doc! {"kind": "undispatched"}, FinalityShape::Undispatched),
        (
            doc! {"kind": "undispatched", "extra": true},
            FinalityShape::Refused,
        ),
        (
            doc! {"kind": "offline", "sandbox_fence": 1_i64},
            FinalityShape::Offline,
        ),
        (
            doc! {"kind": "offline", "sandbox_fence": 1_i32},
            FinalityShape::Refused,
        ),
        (
            doc! {"kind": "offline", "sandbox_fence": 0_i64},
            FinalityShape::Refused,
        ),
        (
            doc! {"kind": "offline", "sandbox_fence": 1_i64, "extra": true},
            FinalityShape::Refused,
        ),
        (
            doc! {"kind": 1_i32, "sandbox_fence": 1_i64},
            FinalityShape::Provider,
        ),
        (doc! {"sandbox_fence": 1_i64}, FinalityShape::Provider),
    ] {
        assert_eq!(stored_delete_finality_shape(&proof), expected);
    }
}
