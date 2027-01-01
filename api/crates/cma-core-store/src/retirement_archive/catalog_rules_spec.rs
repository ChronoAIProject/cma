verus! {

pub open spec fn archive_policy_checks_rule(policy: Policy, checks: PolicyChecks) -> bool {
    &&& checks.budget_shapes == (policy is Budget)
    &&& checks.document_shapes == (policy is Documents)
    &&& checks.known_version == !(policy is Independent || policy is Empty || policy is Documents)
    &&& checks.empty == (policy is Empty)
    &&& checks.independent == (policy is Independent)
}

pub open spec fn archive_policy_rows_rule(policy: Policy, rows: PolicyRows) -> bool {
    match rows {
        PolicyRows::Nothing => policy is Independent || policy is Empty,
        PolicyRows::Activity => policy is Activity,
        PolicyRows::Owned(OwnedRows::Sandbox(paths)) => policy == Policy::Sandbox(paths),
        PolicyRows::Owned(OwnedRows::Agent(paths)) => policy == Policy::Agent(paths),
        PolicyRows::Owned(OwnedRows::Command) => policy is Command,
        PolicyRows::Owned(OwnedRows::Budget) => policy is Budget,
        PolicyRows::Owned(OwnedRows::Documents) => policy is Documents,
    }
}

pub open spec fn archive_catalog_complete_rule(
    distinct: usize, audited: usize, outside: usize, declared: bool, deployment: bool, complete: bool,
) -> bool {
    complete == (distinct == audited + outside && declared && deployment)
}

pub open spec fn archive_manifest_collection_rule(creation: bool, outside: bool, deployment: bool, covered: bool) -> bool {
    covered == !(creation || outside || deployment)
}

pub open spec fn archive_first_name_rule(names: Seq<&str>, name: Seq<char>, found: Option<usize>) -> bool {
    match found {
        Some(index) => {
            &&& index < names.len()
            &&& names[index as int]@ == name
            &&& forall |i: int| 0 <= i < index ==> names[i]@ != name
        },
        None => forall |i: int| 0 <= i < names.len() ==> names[i]@ != name,
    }
}

pub open spec fn archive_census_compare_rule(current: bool, same: bool, compare: CensusCompare) -> bool {
    &&& (compare == CensusCompare::Refuse <==> !current)
    &&& (compare == CensusCompare::Reduce <==> current && !same)
}

pub open spec fn archive_sandbox_collection_rule(collection: &str, sandbox: bool) -> bool {
    sandbox == (collection@ == "sandboxes"@)
}

pub open spec fn archive_deployment_independent_rule(policies: Seq<Option<Policy>>, independent: bool) -> bool {
    independent == forall |i: int| 0 <= i < policies.len() ==> #[trigger] policies[i] == Some(Policy::Independent)
}

pub open spec fn archive_records_fit_rule(compatible: Seq<bool>, fit: bool) -> bool {
    fit == forall |i: int| 0 <= i < compatible.len() ==> #[trigger] compatible[i]
}

}
