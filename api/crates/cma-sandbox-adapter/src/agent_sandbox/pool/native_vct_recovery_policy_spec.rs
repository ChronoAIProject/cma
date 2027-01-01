verus! {

pub open spec fn native_recovery_claim_name_rule(original: &str, desired: &str, result: bool) -> bool {
    result <==> original@ == desired@
}

pub open spec fn native_receipt_claim_name_rule(
    legacy: Option<String>, observed: &str, v2: String, result: Option<String>,
) -> bool {
    result == if observed@ == v2@ { Some(v2) } else { legacy }
}

pub open spec fn native_recovery_live_rule<T>(observed: Option<(T, bool)>, result: Option<T>) -> bool {
    result == match observed {
        Some((object, false)) => Some(object),
        _ => None,
    }
}

pub open spec fn native_recovery_uid_rule(observed: Option<&str>, original: &str, result: bool) -> bool {
    result <==> observed.is_some() && observed.unwrap()@ == original@
}

pub open spec fn native_recovery_origin_rule(
    request_matches: bool, observed_uid: &str, original_uid: &str,
    observed_name: Option<&str>, original_name: Option<&str>, result: bool,
) -> bool {
    result <==> {
        &&& request_matches
        &&& observed_uid@ == original_uid@
        &&& (original_name.is_none() ||
            observed_name.is_some() && observed_name.unwrap()@ == original_name.unwrap()@)
    }
}

pub open spec fn native_recovery_spec_rule<E>(
    observed: Result<bool, MemberSpecError<E>>,
    result: Result<Option<bool>, E>,
) -> bool {
    result == match observed {
        Ok(true) => Ok(Some(false)),
        Ok(false) => Ok(None),
        Err(MemberSpecError::Drifted) => Ok(Some(true)),
        Err(MemberSpecError::Refused(error)) => Err(error),
    }
}

pub open spec fn native_recovery_attachment_rule<T, E>(
    drifted: bool, attachment: Result<T, E>, drift: E, result: Result<T, E>,
) -> bool {
    result == match attachment {
        Err(error) => Err(error),
        Ok(_) if drifted => Err(drift),
        Ok(attachment) => Ok(attachment),
    }
}

pub open spec fn known_native_home_origin_rule<T>(
    observed: Option<(T, bool)>, result: Result<Option<T>, ()>,
) -> bool {
    match observed {
        None => result == Ok(None),
        Some((origin, matches)) => result == if matches { Ok(Some(origin)) } else { Err(()) },
    }
}

pub open spec fn ready_native_attachment_rule<T>(ready: bool, attachment: T, result: Option<T>) -> bool {
    result == if ready { Some(attachment) } else { None }
}

}
