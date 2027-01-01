verus! {
    pub open spec fn size_rule(bytes: usize) -> bool {
        bytes < 8193
    }

    pub open spec fn authority_rule(epoch: u64, fence: Option<u64>, generation: Option<u64>) -> bool {
        1 <= epoch <= 9_007_199_254_740_991
            && (fence.is_none() || 1 <= fence.unwrap() <= 9_007_199_254_740_991)
            && (generation.is_none() || 1 <= generation.unwrap() <= 9_007_199_254_740_991)
    }

    pub open spec fn source_rule(source: Source) -> Seq<char> {
        if source == Source::K8sOperator { "k8s_operator"@ }
        else if source == Source::Operator { "operator"@ }
        else { "runner"@ }
    }

    pub open spec fn source_pair_rule(fault: bool, identity: bool, source: Source) -> bool {
        if source == Source::QualificationHook {
            !fault && !identity
        } else {
            fault && identity
        }
    }

    pub open spec fn row_rule(row: Seq<char>) -> bool {
        let control = row == "8.1-1A"@ || row == "8.1-1B"@ || row == "8.1-2"@
            || row == "8.1-3"@ || row == "8.1-4"@ || row == "8.1-5"@ || row == "8.1-6"@
            || row == "8.1-7"@ || row == "8.1-8"@ || row == "8.1-9"@;
        let ownership = row == "8.2-1"@ || row == "8.2-2"@ || row == "8.2-3"@ || row == "8.2-4"@;
        let runtime = row == "8.3-1"@ || row == "8.3-2"@ || row == "8.3-3"@
            || row == "8.3-4"@ || row == "8.3-5"@;
        control || ownership || runtime
    }
}
