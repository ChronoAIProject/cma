verus! {

pub open spec fn standalone_diagnostic_rule(result: &'static str) -> bool {
    result == "sandbox-model transactions require a replica set or mongos"
}

}
