verus! {
    pub open spec fn same_file_rule(original: (u64, u64), current: (u64, u64), same: bool) -> bool {
        same <==> original == current
    }
}
