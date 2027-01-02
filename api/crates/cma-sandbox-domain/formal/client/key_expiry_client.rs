use cma_sandbox_domain::key_expiry::{key_expired_for_retirement, retirement_expiry_ceiling_ms};

use cma_sandbox_domain::retirement_expiry_evidence::{
    covered_expiry_key, covered_retirement_key, expiry_target_covered, retirement_expiry_evidence_matches,
    valid_expiry_key, AcceptedExpiryIdentity,
    ExpiryIssuance, ExpiryTarget, RetirementExpiryEvidence, SealedExpiryTarget,
};

verus! {

pub fn check_expiry_ceiling_boundaries() {
    let missing_expiry = retirement_expiry_ceiling_ms(None, Some(98));
    let missing_issue = retirement_expiry_ceiling_ms(Some(99), None);
    let equal = retirement_expiry_ceiling_ms(Some(99), Some(99));
    let reversed = retirement_expiry_ceiling_ms(Some(98), Some(99));
    let overflow = retirement_expiry_ceiling_ms(Some(9_223_372_036_854_775), Some(98));
    let largest = retirement_expiry_ceiling_ms(Some(9_223_372_036_854_774), Some(98));
    let ceiling = retirement_expiry_ceiling_ms(Some(99), Some(98));
    assert(missing_expiry.is_none() && missing_issue.is_none() && equal.is_none() && reversed.is_none());
    assert(overflow.is_none());
    // Both representable bounds include the next whole second.
    assert(ceiling == Some(100_000) && largest == Some(9_223_372_036_854_775_000)); // checks expiry_ceiling_rule with check_expiry_ceiling_boundaries in retirement_key_expiry_boundaries
    let too_early = key_expired_for_retirement(ceiling, 99_000, 3_999_999);
    let due = key_expired_for_retirement(ceiling, 99_000, 4_000_000);
    assert(!too_early);
    assert(due);
}

pub fn check_key_expiry_boundaries() {
    let expiry = Some(100_000i64);
    let missing = key_expired_for_retirement(None, 90_000, 4_000_000);
    let future = key_expired_for_retirement(expiry, 90_000, 99_999);
    let recent = key_expired_for_retirement(expiry, 90_000, 3_999_999);
    let backwards = key_expired_for_retirement(expiry, 4_000_001, 4_000_000);
    let exact = key_expired_for_retirement(expiry, 90_000, 4_000_000);
    let later = key_expired_for_retirement(expiry, 4_000_000, 4_000_001);
    let equal_clock = key_expired_for_retirement(expiry, 4_000_000, 4_000_000);
    let overflow = key_expired_for_retirement(Some(i64::MAX - 1), 90_000, i64::MAX);
    assert(!missing);
    assert(!future);
    assert(!recent);
    assert(!backwards);
    assert(exact); // checks key_expiry_rule with check_key_expiry_boundaries in retirement_key_expiry_boundaries
    assert(later);
    assert(equal_clock);
    assert(!overflow);
}

pub fn check_key_expiry_all_inputs(expiry: Option<i64>, observed: i64, now: i64) {
    let ended = key_expired_for_retirement(expiry, observed, now);
    assert(expiry.is_none() || now < observed ==> !ended);
    if let Some(expiry) = expiry {
        assert(ended ==> now as int - expiry as int >= 3_900_000);
        assert(now >= observed && now as int - expiry as int >= 3_900_000 ==> ended);
    }
}

pub fn check_covered_expiry_key() {
    proof {
        reveal_strlit("original");
        reveal_strlit("other");
    }
    let issuance = ExpiryIssuance { operation: "op", digest: "receipt", generation: 8 };
    let key = SealedExpiryTarget {
        target: ExpiryTarget::Key { issuer: "issuer", id: "original" },
        issuance: Some(issuance),
    };
    let second = SealedExpiryTarget {
        target: ExpiryTarget::Key { issuer: "issuer", id: "other" },
        issuance: Some(issuance),
    };
    let linked = SealedExpiryTarget {
        target: ExpiryTarget::Mint { issuer: "issuer", operation: "op", digest: "receipt" },
        issuance: Some(issuance),
    };
    let unlinked = SealedExpiryTarget { target: linked.target, issuance: None };
    let matching: [SealedExpiryTarget<'_>; 2] = [linked, key];
    let duplicate: [SealedExpiryTarget<'_>; 2] = [key, second];
    let mismatch: [SealedExpiryTarget<'_>; 2] = [key, unlinked];
    proof {
        assert(valid_expiry_key(matching@, 1)) by {
            assert forall |i: int| 0 <= i < matching@.len()
                && (#[trigger] matching@[i]).target is Key implies i == 1 by {
                if i == 0 {
                    assert(matching@[0].target is Mint);
                }
            }
        }
        assert forall |i: int| 0 <= i < matching@.len()
            implies expiry_target_covered(matching@[1], #[trigger] matching@[i]) by {
            if i == 0 {
                assert(matching@[0].target is Mint);
            } else {
                assert(matching@[1].target is Key);
            }
        }
    }
    let covered = covered_expiry_key(&matching);
    let second_key = covered_expiry_key(&duplicate);
    let missing_issuance = covered_expiry_key(&mismatch);
    assert(covered == Some(1)); // checks covered_expiry_key_rule with check_covered_expiry_key in retirement_credential_evidence_boundaries
    assert(second_key.is_none());
    assert(missing_issuance.is_none());
}

pub fn check_covered_retirement_key() {
    let key = SealedExpiryTarget {
        target: ExpiryTarget::Key { issuer: "issuer", id: "original" },
        issuance: None,
    };
    let mint = SealedExpiryTarget {
        target: ExpiryTarget::Mint { issuer: "issuer", operation: "op", digest: "receipt" },
        issuance: None,
    };
    let one = covered_retirement_key(true, true, true, &[key]);
    let mint_only = covered_retirement_key(true, true, true, &[mint]);
    let wrong = covered_retirement_key(false, true, true, &[key]);
    let other = covered_retirement_key(true, false, true, &[key]);
    let mismatch = covered_retirement_key(true, true, false, &[key]);
    assert(wrong.is_none() && other.is_none() && mismatch.is_none());
    assert(one == Some(0) && mint_only.is_none()); // checks covered_retirement_key_rule with check_covered_retirement_key in only_a_covered_credential_debt_names_the_single_key
}

pub fn check_retirement_expiry_evidence() {
    proof {
        reveal_strlit("owner");
        reveal_strlit("other-owner");
        reveal_strlit("key");
        reveal_strlit("other-key");
    }
    let issuance = ExpiryIssuance { operation: "op", digest: "receipt", generation: 8 };
    let sealed = AcceptedExpiryIdentity { sandbox: "sandbox", owner: "owner", issuer: "issuer", issuance };
    let mismatch = AcceptedExpiryIdentity { owner: "other-owner", ..sealed };
    let same = retirement_expiry_evidence_matches(RetirementExpiryEvidence::Accepted { sealed, is_accepted: true, recorded: Some(sealed) });
    let changed = retirement_expiry_evidence_matches(RetirementExpiryEvidence::Accepted { sealed, is_accepted: true, recorded: Some(mismatch) });
    let missing = retirement_expiry_evidence_matches(RetirementExpiryEvidence::Accepted { sealed, is_accepted: true, recorded: None });
    let unknown = retirement_expiry_evidence_matches(RetirementExpiryEvidence::Accepted {
        sealed, is_accepted: false, recorded: Some(sealed),
    });
    let key = ExpiryTarget::Key { issuer: "issuer", id: "key" };
    let other_key = ExpiryTarget::Key { issuer: "issuer", id: "other-key" };
    let stored = retirement_expiry_evidence_matches(RetirementExpiryEvidence::Receipt {
        key, issuance, receipt_key: key, receipt_issuance: issuance, bound_ms: 1000,
    });
    let wrong_receipt = retirement_expiry_evidence_matches(RetirementExpiryEvidence::Receipt {
        key, issuance, receipt_key: other_key, receipt_issuance: issuance, bound_ms: 1000,
    });
    assert(same && !changed && !missing && !unknown);
    assert(stored && !wrong_receipt); // checks retirement_expiry_evidence_rule with check_retirement_expiry_evidence in retirement_credential_evidence_boundaries
}

} // verus!
