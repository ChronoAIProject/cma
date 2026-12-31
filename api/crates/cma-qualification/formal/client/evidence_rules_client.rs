use cma_qualification::proof_rules::evidence_rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_size(bytes: usize) {
        let result = receipt_size(bytes);
        assert(result <==> bytes <= 8192); // checks size_rule with evidence_rules::check_size in evidence::source_scope_and_receipt_limits
        let last = receipt_size(8192);
        let over = receipt_size(8193);
        assert(last && !over);
    }

    pub fn check_authority(epoch: u64, fence: Option<u64>, generation: Option<u64>) {
        let result = authority(epoch, fence, generation);
        assert(result ==> 1 <= epoch <= 9_007_199_254_740_991 && (fence.is_none() || 1 <= fence.unwrap() <= 9_007_199_254_740_991) && (generation.is_none() || 1 <= generation.unwrap() <= 9_007_199_254_740_991)); // checks authority_rule with evidence_rules::check_authority in evidence::authority_epoch_boundaries
        let minimum = authority(1, None, None);
        let zero = authority(1, Some(0), None);
        let large = authority(1, None, Some(9_007_199_254_740_992));
        assert(minimum && !zero && !large);
    }

    pub fn check_source(source: Source) {
        let name = source.schema_source();
        assert(name@ == "runner"@ <==> source == Source::QualificationHook); // checks source_rule with evidence_rules::check_source in evidence::source_scope_and_receipt_limits
        let hook = Source::QualificationHook.schema_source();
        let operator = Source::Operator.schema_source();
        assert(hook@ == "runner"@ && operator@ == "operator"@);
    }

    pub fn check_source_pair(fault: bool, identity: bool, source: Source) {
        let result = valid_source(fault, identity, source);
        assert(result <==> fault == identity && (fault <==> source != Source::QualificationHook)); // checks source_pair_rule with evidence_rules::check_source_pair in evidence::source_scope_and_receipt_limits
        let local = valid_source(false, false, Source::QualificationHook);
        let operator = valid_source(true, true, Source::K8sOperator);
        let invalid = valid_source(true, false, Source::Operator);
        assert(local && operator && !invalid);
    }

    pub fn check_row(row: &str) {
        let result = known_row(row);
        assert(result ==> row@ != "8.1-1"@ && row@ != "8.3-6"@); // checks row_rule with evidence_rules::check_row in evidence::source_scope_and_receipt_limits
        let first = known_row("8.1-1A");
        let last = known_row("8.3-5");
        let unknown = known_row("8.3-6");
        assert(first && last && !unknown);
    }
}
