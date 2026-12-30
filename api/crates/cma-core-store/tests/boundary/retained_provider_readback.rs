use cma_core_store::retained_provider_readback::{provider_filter, provider_row_matches};
use mongodb::bson::{doc, Bson};

#[test]
fn retained_provider_readback_keeps_original_counter_shape() {
    let current = doc! { "op_attempt": 2_i32, "runtime_generation": 7_i64 };
    assert!(provider_row_matches(&current, 2, 7));
    assert!(!provider_row_matches(&current, 3, 7));
    assert!(!provider_row_matches(&current, 2, 8));
    assert!(provider_row_matches(
        &doc! { "runtime_generation": 7_i32 },
        0,
        7,
    ));
    assert!(!provider_row_matches(&doc! {}, 0, 0));
    for invalid in [
        Bson::Null,
        Bson::Int64(-1),
        Bson::Double(0.0),
        Bson::String("0".into()),
    ] {
        assert!(!provider_row_matches(
            &doc! { "op_attempt": invalid.clone(), "runtime_generation": 7_i64 },
            0,
            7,
        ));
        assert!(!provider_row_matches(
            &doc! { "runtime_generation": invalid },
            0,
            0,
        ));
    }
    assert!(provider_row_matches(
        &doc! { "op_attempt": i64::from(u32::MAX), "runtime_generation": i64::MAX },
        u32::MAX,
        i64::MAX as u64,
    ));

    assert_eq!(
        provider_filter(doc! {"phase": "executing"}, doc! {"receipt": true}, doc! {}),
        doc! {"$and": [{"phase": "executing"}, {"receipt": true}, {}]},
    );
}
