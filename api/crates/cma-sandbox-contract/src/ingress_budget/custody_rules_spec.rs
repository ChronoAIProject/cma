verus! {

pub open spec fn required_custody_rule(
    same_root: bool, required_match: Option<bool>, result: bool,
) -> bool {
    result <==> (same_root && (required_match == None || required_match == Some(true)))
}

pub open spec fn exact_custody_domain_rule(
    same_root: bool, exact_attachment: bool, result: bool,
) -> bool {
    result <==> (same_root && exact_attachment)
}

pub open spec fn retained_custody_action_rule(
    same_root: bool, slots: Attachments, result: Retention,
) -> bool {
    if !same_root {
        result == Retention::Refuse
    } else {
        match slots {
            Attachments::TargetMissing => result == Retention::Copy,
            Attachments::SourceMissing => result == Retention::Keep,
            Attachments::Both { same } => {
                if same { result == Retention::Keep } else { result == Retention::Refuse }
            },
        }
    }
}

pub open spec fn exact_scope_transfer_rule(observed: Option<bool>, result: bool) -> bool {
    result <==> observed == Some(true)
}

pub open spec fn scope_for_sharing_rule<S>(scope: Option<S>, result: Result<S, &'static str>) -> bool {
    match scope {
        Some(owner) => result == Ok(owner),
        None => result matches Err(phase) && phase@ == "unowned result sharing"@,
    }
}

pub open spec fn attach_result_scope_rule<T, E, S>(
    value: Result<T, E>, scope: Option<S>, result: Result<(T, Option<S>), (E, Option<S>)>,
) -> bool {
    match value {
        Ok(payload) => result == Ok((payload, scope)),
        Err(error) => result == Err((error, scope)),
    }
}

pub open spec fn inherit_scope_rule<S, F>(
    scope: Option<S>, future: F, result: Result<(S, F), F>,
) -> bool {
    match scope {
        Some(owner) => result == Ok((owner, future)),
        None => result == Err(future),
    }
}

}
