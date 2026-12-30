verus! {
    pub open spec fn bulk_fallback_rule(failure: BulkFailure, result: bool) -> bool {
        result <==> (failure == BulkFailure::IncompatibleServer || failure == BulkFailure::Command(59))
    }

    pub open spec fn bulk_update_rule(matched: Option<u64>, result: bool) -> bool {
        result <==> matched == Some(1u64)
    }

    pub open spec fn bulk_missing_rule(acked: Seq<bool>, result: Option<usize>) -> bool {
        match result {
            None => forall |i: int| 0 <= i < acked.len() ==> #[trigger] acked[i],
            Some(first) => first < acked.len() && !acked[first as int]
                && (forall |i: int| 0 <= i < first ==> #[trigger] acked[i]),
        }
    }

    pub open spec fn bulk_claim_rule(claim: ClaimWrite, result: bool) -> bool {
        result <==> (claim == ClaimWrite::Inserted || claim == ClaimWrite::Updated(Some(1u64)))
    }
}
