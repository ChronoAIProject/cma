verus! {

pub open spec fn artifact_disposition_rule(identifier: &str, value: &String) -> bool {
    value@ == "attachment; filename=\"artifact-"@ + identifier@ + ".bin\""@
}

}
