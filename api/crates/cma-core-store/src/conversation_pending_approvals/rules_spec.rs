verus! {
    pub open spec fn approval_suffix_rule(enabled: bool, verified_prefix: bool, segmented: bool, last: u64, result: Option<Suffix>) -> bool {
        let certified = enabled && (verified_prefix || segmented);
        match result {
            None => !certified || last <= 200,
            Some(read) => certified && read.after > 0 && read.through == last
                && (read.through as int) - read.after as int == 200 && read.bytes == 4194304,
        }
    }

    pub open spec fn approval_fallback_rule<T>(pending: Option<T>, last: u64, result: Projection<T>) -> bool {
        match result {
            Projection::Complete(entries) => pending == Some(entries),
            Projection::ReadPrefix(through) => pending.is_none() && through == last,
        }
    }
}
