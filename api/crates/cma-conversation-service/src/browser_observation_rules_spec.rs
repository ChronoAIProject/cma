verus! {

pub open spec fn browser_observation_action_rule(
    enabled: Option<bool>, release: bool, observer: bool, result: BrowserObservationAction,
) -> bool {
    match result {
        BrowserObservationAction::SetEnabled(value) => enabled == Some(value),
        BrowserObservationAction::Release => enabled is None && release,
        BrowserObservationAction::Observe => enabled is None && !release && observer,
        BrowserObservationAction::Status => enabled is None && !release && !observer,
    }
}

pub open spec fn browser_observer_byte(byte: u8) -> bool {
    (b'a' <= byte <= b'z') || (b'A' <= byte <= b'Z') || (b'0' <= byte <= b'9') || byte == b'-'
}

pub open spec fn browser_observer_spelling_rule(observer: Seq<u8>, result: bool) -> bool {
    result <==> 1 <= observer.len() <= 64
        && (forall |i: int| 0 <= i < observer.len() ==> browser_observer_byte(#[trigger] observer[i]))
}

pub open spec fn browser_observation_receipt_rule(
    expected: ObservationIdentity<'_>, observed: ObservationIdentity<'_>,
    valid: Option<bool>, frame: bool, idle: bool, result: ObservationReceipt,
) -> bool {
    let addressed = expected.agent@ == observed.agent@ && expected.boot@ == observed.boot@;
    let context = expected.context is None || (expected.context matches Some(context)
        && observed.context matches Some(actual) && context@ == actual@) || (!frame && idle);
    match result {
        ObservationReceipt::Conflict => !addressed || valid == Some(false) || (valid == Some(true) && !context),
        ObservationReceipt::Validate => addressed && valid is None,
        ObservationReceipt::Accept => addressed && valid == Some(true) && context,
    }
}

pub open spec fn browser_enable_permission_rule(
    action: BrowserObservationAction, permitted: Option<bool>, result: BrowserEnable,
) -> bool {
    let enables = action == BrowserObservationAction::SetEnabled(true);
    match result {
        BrowserEnable::CheckPermission => enables && permitted is None,
        BrowserEnable::Refuse => enables && permitted == Some(false),
        BrowserEnable::Proceed => !enables || permitted == Some(true),
    }
}

pub open spec fn browser_feature_probe_rule(adapter: bool, active: bool, result: BrowserProbe) -> bool {
    match result {
        BrowserProbe::Unsupported => !adapter,
        BrowserProbe::Paused => adapter && !active,
        BrowserProbe::Runtime => adapter && active,
    }
}

}
