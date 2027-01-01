verus! {

pub open spec fn browser_control_access_rule(status: bool, operation: bool, access: ControlAccess) -> bool {
    match access {
        ControlAccess::History => status && !operation,
        ControlAccess::OperationStatus => status && operation,
        ControlAccess::Mutation => !status,
    }
}

pub open spec fn browser_control_incarnation_rule(
    actual: Option<&str>, expected: &str, result: IncarnationCheck,
) -> bool {
    match result {
        IncarnationCheck::Missing => actual is None,
        IncarnationCheck::Conflict => actual matches Some(value) && value@ != expected@,
        IncarnationCheck::Current => actual matches Some(value) && value@ == expected@,
    }
}

pub open spec fn browser_control_replayed_rule(
    requested: Option<u64>, operation: Option<u64>, observed: u64, accepted: bool,
) -> bool {
    accepted <==> (requested matches Some(before) && operation matches Some(changed)
        && before < changed <= observed)
}

pub open spec fn browser_control_feature_rule(
    adapter: bool, unsupported: bool, manage: Option<bool>, available: bool, result: ControlFeature,
) -> bool {
    let supported = adapter && !unsupported;
    match result {
        ControlFeature::Unsupported => !supported,
        ControlFeature::CheckPermission => supported && manage is None,
        ControlFeature::Forbidden => supported && manage == Some(false),
        ControlFeature::Disabled => supported && manage == Some(true) && !available,
        ControlFeature::Observe => supported && manage == Some(true) && available,
    }
}

pub open spec fn browser_control_operation_view(operation: Option<&str>) -> Option<Seq<char>> {
    match operation {
        Some(id) => Some(id@),
        None => None,
    }
}

pub open spec fn browser_control_receipt_rule(
    expected: BrowserControlIdentity<'_>, agent: &str, boot: &str, context: &str,
    operation: Option<&str>, status_valid: Option<bool>, context_valid: Option<bool>,
    result: ControlReceipt,
) -> bool {
    let identity = expected.agent@ == agent@ && expected.boot@ == boot@
        && (expected.context is None || (expected.context matches Some(value) && value@ == context@))
        && browser_control_operation_view(expected.operation) == browser_control_operation_view(operation);
    match result {
        ControlReceipt::Conflict => !identity || status_valid == Some(false)
            || (status_valid == Some(true) && context_valid == Some(false)),
        ControlReceipt::CheckStatus => identity && status_valid is None,
        ControlReceipt::CheckContext => identity && status_valid == Some(true) && context_valid is None,
        ControlReceipt::Accept => identity && status_valid == Some(true) && context_valid == Some(true),
    }
}

pub open spec fn browser_control_key_rule(access: ControlAccess, parsed: Option<bool>, result: BrowserKeyRead) -> bool {
    let requires_key = access != ControlAccess::History;
    match result {
        BrowserKeyRead::Parse => requires_key && parsed is None,
        BrowserKeyRead::Use => !requires_key || parsed == Some(true),
        BrowserKeyRead::Refuse => requires_key && parsed == Some(false),
    }
}

pub open spec fn browser_takeover_rule(bypass: bool, permitted: Option<bool>, result: BrowserTakeover) -> bool {
    match result {
        BrowserTakeover::ReadPermission => !bypass && permitted is None,
        BrowserTakeover::RecoverExisting => !bypass && permitted == Some(false),
        BrowserTakeover::Proceed => bypass || permitted == Some(true),
    }
}

pub open spec fn browser_control_observation_rule(known: bool, unsupported: bool, result: BrowserControlObservation) -> bool {
    match result {
        BrowserControlObservation::Available => known,
        BrowserControlObservation::Unsupported => !known && unsupported,
        BrowserControlObservation::Unknown => !known && !unsupported,
    }
}

}
