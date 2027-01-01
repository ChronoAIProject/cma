verus! {
    pub open spec fn unclaimed_revive_custody(
        status: Option<&str>, has_revive: bool, result: bool,
    ) -> bool {
        result <==> (has_revive && (status matches Some(value) && value@ == "admitted"@))
    }

    #[verifier::prophetic]
    pub open spec fn unclaimed_refusal_identity<
        'a, Receipt, MatchReceipt: Fn(&'a Receipt, &'a Receipt) -> bool,
    >(
        observed: &'a Receipt, expected: &'a Receipt, observed_key: &str, expected_key: &str,
        same_receipt: MatchReceipt, result: bool,
    ) -> bool {
        let receipts = (observed, expected);
        let matching_key = observed_key@ == expected_key@;
        (same_receipt.ensures(receipts, true) && result == matching_key)
            || (same_receipt.ensures(receipts, false) && !result)
    }

    pub open spec fn unclaimed_refusal_write_order(plan: [RefusalWrite; 3]) -> bool {
        &&& plan@[0] is FenceParent
        &&& plan@[1] is WriteCommand
        &&& plan@[2] is ReleaseBudget
    }
}
