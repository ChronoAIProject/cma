verus! {

pub open spec fn census_bypasses_annotation_rule(
    owned: bool, exact_home_name: bool, result: bool,
) -> bool {
    result <==> owned || exact_home_name
}

pub open spec fn census_orphaned_owner_rule(
    api_version: &str, kind: &str, live: bool, result: bool,
) -> bool {
    result <==> api_version@ == "agents.x-k8s.io/v1beta1"@ && kind@ == "Sandbox"@ && !live
}

pub open spec fn census_annotation_outcome_rule(
    direct_valid: Option<bool>, origin_scoped: bool, result: Result<bool, ()>,
) -> bool {
    result == if origin_scoped {
        Ok(true)
    } else if direct_valid == Some(false) {
        Err(())
    } else {
        Ok(false)
    }
}


pub open spec fn census_direct_id_matches_rule(
    direct_valid: Option<bool>, in_scope: bool, result: bool,
) -> bool {
    result <==> direct_valid == Some(true) && in_scope
}

pub open spec fn census_reference_prefix(observed: Seq<bool>, end: int) -> bool {
    exists|i: int| 0 <= i < end && #[trigger] observed[i]
}

pub open spec fn census_any_reference_rule(observed: Seq<bool>, result: bool) -> bool {
    result <==> census_reference_prefix(observed, observed.len() as int)
}

}
