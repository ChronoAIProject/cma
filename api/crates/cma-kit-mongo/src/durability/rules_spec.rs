verus! {
    pub open spec fn majority_collection_options_rule(
        name: &str,
        options: MajorityCollectionOptions<'_>,
    ) -> bool {
        options.name@ == name@ && options.majority_read && options.majority_write
    }
}
