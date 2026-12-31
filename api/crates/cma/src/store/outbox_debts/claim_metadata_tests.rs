mod tests {
    use cma_core_store::outbox_debt_state::counters_exhausted;
    use mongodb::bson::{doc, Bson};

    use super::super::{
        fields::{read_claim_metadata, stored_attempts},
        WriterError,
    };

    #[test]
    fn stored_counters_exhaust_at_the_exact_signed_limit() {
        let ceiling = i64::MAX as u64;
        assert!(!counters_exhausted(ceiling - 1, Some(ceiling - 1)));
        assert!(counters_exhausted(ceiling, None));
        assert!(counters_exhausted(0, Some(ceiling)));
        assert!(!counters_exhausted(u64::MAX, Some(u64::MAX)));
    }

    #[test]
    fn stored_claim_bson_retains_widths_and_refusal_categories() {
        let row = doc! {
            "claim_revision": 9_i32,
            "attempts": 0_i64,
            "claim": { "member": " owner ", "expires_at_ms": 7_i64, "invalid_metadata": false },
        };
        assert!(read_claim_metadata(&row).valid);
        assert_eq!(read_claim_metadata(&row).revision, Some(9));
        assert_eq!(stored_attempts(&row).unwrap(), 0);

        let row = doc! { "claim_revision": 2_i64, "claim": Bson::Null, "attempts": -1_i32 };
        assert!(!read_claim_metadata(&row).valid);
        assert_eq!(read_claim_metadata(&row).revision, Some(2));
        assert!(matches!(
            stored_attempts(&row),
            Err(WriterError::Invalid("stored attempts"))
        ));

        let row = doc! { "claim_revision": "2", "attempts": "0" };
        assert!(!read_claim_metadata(&row).valid);
        assert_eq!(read_claim_metadata(&row).revision, None);
        assert!(matches!(
            stored_attempts(&row),
            Err(WriterError::Invalid("stored integer"))
        ));
    }
}
