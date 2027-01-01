verus! {

pub open spec fn retirement_runtime_origin_rule(
    uid: &str, member: Option<&str>, expected_uid: &str, expected_name: &str, result: bool,
) -> bool {
    result == (uid@ == expected_uid@ && match member {
        Some(name) => name@ == expected_name@,
        None => false,
    })
}

pub open spec fn runtime_owner_rule(owner: Option<&str>, deployment: &str, result: bool) -> bool {
    result == match owner { Some(value) => value@ == deployment@, None => true }
}

pub open spec fn runtime_annotation_rule(
    native: bool, key: &str, requested: &str, observed: Option<&str>, result: bool,
) -> bool {
    result == match observed {
        None => true,
        Some(value) => native && value@ == requested@
            && (key@ == "cma/sandbox"@ || key@ == "cma/runtime-generation"@),
    }
}

pub open spec fn runtime_mode_rule(has_spec: bool, mode: Option<&str>, result: bool) -> bool {
    result == (!has_spec && match mode { Some(value) => value@ == "Running"@, None => true })
}

pub open spec fn runtime_claim_rule(
    recorded: (&str, &str, Option<&str>), observed: (&str, &str, Option<&str>), result: bool,
) -> bool {
    result == (recorded.0@ == observed.0@ && recorded.1@ == observed.1@
        && match (recorded.2, observed.2) {
            (Some(recorded), Some(observed)) => recorded@ == observed@,
            (None, _) => true,
            _ => false,
        })
}

pub open spec fn runtime_generation_rule(observed: Option<&str>, expected: &str, result: bool) -> bool {
    result == match observed { Some(value) => value@ == expected@, None => false }
}

pub open spec fn runtime_pool_image_rule(upgraded: bool, running_original: bool, result: bool) -> bool {
    result == (!upgraded && running_original)
}

pub open spec fn runtime_annotations_prefix(
    observations: Seq<(&str, &str, Option<&str>)>, native: bool, end: int,
) -> bool {
    forall|i: int| 0 <= i < end ==> {
        let observation = #[trigger] observations[i];
        match observation.2 {
            None => true,
            Some(value) => native && value@ == observation.1@
                && (observation.0@ == "cma/sandbox"@ || observation.0@ == "cma/runtime-generation"@),
        }
    }
}

pub open spec fn runtime_annotations_rule(
    observations: Seq<(&str, &str, Option<&str>)>, native: bool, result: bool,
) -> bool {
    result <==> runtime_annotations_prefix(observations, native, observations.len() as int)
}

}
