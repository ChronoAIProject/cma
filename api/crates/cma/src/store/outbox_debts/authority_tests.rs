use super::*;

fn claim(stored_effect: Document) -> ClaimToken {
    ClaimToken {
        debt_key: "debt".into(),
        member: "member".into(),
        revision: 7,
        expires_at_ms: 9_000,
        invalid: None,
        settlement_blocked: false,
        home: None,
        stored_effect,
    }
}

#[test]
fn the_claim_filter_names_the_whole_acquired_claim() {
    // The acquired claim differs from the token on purpose, so that each
    // part of the filter shows from which of the two it was taken.
    let acquired = doc! {"member": "stored", "expires_at_ms": 9_001_i64, "extra": true};
    assert_eq!(
        claim_filter(&claim(doc! {"claim": acquired.clone()})).unwrap(),
        doc! {
            "_id": "debt", "status": "pending", "claim_revision": 7_i64,
            "claim.member": "member", "claim.expires_at_ms": 9_000_i64,
            "$expr": {"$and": [
                {"$eq": ["$claim", {"$literal": acquired.clone()}]},
                {"$gt": ["$claim.expires_at_ms", {"$toLong": "$$NOW"}]},
            ]},
        }
    );
    assert!(matches!(
        claim_filter(&claim(doc! {})),
        Err(WriterError::Invalid("missing acquired claim"))
    ));
    let mut unsigned = claim(doc! {"claim": acquired});
    unsigned.revision = u64::MAX;
    assert!(claim_filter(&unsigned).is_err());
}
