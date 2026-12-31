verus! {

pub open spec fn receiver_expected_container_rule(container_id: Option<&str>, restarts: Option<i32>, result: Option<&str>) -> bool {
    result == if container_id.is_some() && container_id.unwrap()@.len() > 0
        && restarts.is_some() && restarts.unwrap() >= 0 {
        container_id
    } else {
        None
    }
}

pub open spec fn receiver_pod_layout_rule(
    host_network: Option<bool>, ordinary_name: Option<&str>,
    spec_ephemeral: bool, status_ephemeral: bool, restartable_init: bool, result: bool,
) -> bool {
    result <==> {
        &&& host_network != Some(true)
        &&& ordinary_name.is_some() && ordinary_name.unwrap()@ == "runtime"@
        &&& !spec_ephemeral
        &&& !status_ephemeral
        &&& !restartable_init
    }
}

pub open spec fn receiver_status_container_rule(
    name: &str, ready: bool, id: Option<&str>, expected_id: &str, image: &str, result: bool,
) -> bool {
    result <==> {
        &&& name@ == "runtime"@
        &&& ready
        &&& id.is_some() && id.unwrap()@ == expected_id@
        &&& image@.len() > 0
    }
}

pub open spec fn receiver_positive_generation_rule(generation: Option<u64>, result: Option<u64>) -> bool {
    result == if generation.is_some() && generation.unwrap() > 0 { generation } else { None }
}

pub open spec fn receiver_generation_matches_rule(observed: Option<u64>, retained: u64, result: bool) -> bool {
    result <==> observed == Some(retained)
}

}
