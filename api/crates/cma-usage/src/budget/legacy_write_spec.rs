verus! {

pub open spec fn legacy_write_rule(
    key: &str, certified: bool, result: Option<LegacyBudgetWrite<'_>>,
) -> bool {
    match result {
        None => certified,
        Some(write) => {
            &&& !certified
            &&& write.key@ == key@
            &&& write.schema_version == DOCUMENT_SCHEMA_VERSION
            &&& write.guarded_field@ == "record.certification"@
            &&& !write.must_exist
            &&& write.upsert
        },
    }
}

}
