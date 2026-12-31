verus! {

pub open spec fn placement_identity_rule(observed: Option<&str>, retained: &str, result: bool) -> bool {
    result <==> match observed {
        Some(value) => value@ == retained@,
        None => false,
    }
}

pub open spec fn placement_bound_rule(deleting: bool, phase: Option<&str>, result: bool) -> bool {
    result <==> !deleting && match phase {
        Some(value) => value@ == "Bound"@,
        None => false,
    }
}

pub open spec fn attachment_matches_rule(
    deleting: bool, observed: (&str, &str, Option<&str>), retained: (&str, &str, &str),
    status: Option<(bool, bool)>, result: bool,
) -> bool {
    result <==> !deleting
        && observed.0@ == retained.0@
        && observed.1@ == retained.1@
        && (match observed.2 { Some(pv) => pv@ == retained.2@, None => false })
        && status == Some((true, false))
}

pub open spec fn placement_request_matches_rule(
    observed: (Option<u64>, Option<&str>), retained: (u64, &str), result: bool,
) -> bool {
    result <==> observed.0 == Some(retained.0)
        && (match observed.1 { Some(digest) => digest@ == retained.1@, None => false })
}

pub open spec fn placement_home_matches_rule(observed: (&str, &str), retained: (&str, &str), result: bool) -> bool {
    result <==> observed.0@ == retained.0@ && observed.1@ == retained.1@
}

pub open spec fn placement_advances_rule(predecessor: u64, successor: u64, result: bool) -> bool {
    result <==> successor > predecessor
}

pub open spec fn pause_is_fresh_rule(now: Option<u64>, observed: u64, result: bool) -> bool {
    result <==> match now {
        Some(now) => observed <= now && now as int <= observed as int + 60_000,
        None => false,
    }
}

pub open spec fn placement_record_fits_rule(bytes: usize, result: bool) -> bool {
    result <==> bytes <= 2048
}

pub open spec fn placement_pod_live_rule(owned: bool, deleting: bool, uid: Option<&str>, result: bool) -> bool {
    result <==> owned && !deleting && uid.is_some()
}

pub open spec fn placement_attachment_uid_rule(bytes: usize, contains_control: bool, result: bool) -> bool {
    result <==> 1 <= bytes && bytes <= 253 && !contains_control
}

pub open spec fn placement_node_name_rule(bytes: usize, labels_valid: bool, result: bool) -> bool {
    result <==> bytes <= 253 && labels_valid
}

pub open spec fn placement_native_record_rule<T>(decoded: Option<T>, native_vct: bool, result: Result<Option<T>, ()>) -> bool {
    match decoded {
        None => result == Ok(None),
        Some(record) => if native_vct { result == Ok(Some(record)) } else { result == Err(()) },
    }
}

}
