use cma_core_store::sandbox_storage::retirement_credential_marker::require_accounted_marker;
use mongodb::bson::{doc, Bson};

#[test]
fn checks_the_bson_width_and_original_retirement_intent() {
    assert_eq!(require_accounted_marker(&doc! {}, false), Ok(()));
    for marker in [Bson::Int32(0), Bson::Int64(0)] {
        assert_eq!(
            require_accounted_marker(&doc! { "credential_issuance_fence": marker }, false),
            Ok(())
        );
    }
    assert_eq!(
        require_accounted_marker(&doc! { "credential_issuance_fence": i64::MAX }, true),
        Ok(())
    );
    assert_eq!(
        require_accounted_marker(&doc! { "credential_issuance_fence": 1_i64 }, false),
        Err("retirement credential issuance fence has no original intent")
    );
    for marker in [
        Bson::Int32(1),
        Bson::Int32(-1),
        Bson::Int64(-1),
        Bson::Null,
        Bson::String("1".into()),
    ] {
        for accounted in [false, true] {
            assert_eq!(
                require_accounted_marker(
                    &doc! { "credential_issuance_fence": marker.clone() },
                    accounted
                ),
                Err("invalid retirement credential issuance fence")
            );
        }
    }
}
