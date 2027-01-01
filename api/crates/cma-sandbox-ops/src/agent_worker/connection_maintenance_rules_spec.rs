verus! {

pub open spec fn connection_maintenance_rule<'a>(
    applied: u64,
    eligible: bool,
    baseline: u64,
    migration: Option<(u64, &'a str)>,
    attempts: u64,
    action: ConnectionMaintenance<'a>,
) -> bool {
    let desired = match migration { Some((revision, _)) => revision, None => baseline };
    let origin = match migration { Some((_, origin)) => Some(origin), None => None };
    let permits_attempt = eligible && (migration is None || attempts < 2);
    &&& (action is Current <==> desired <= applied)
    &&& (action is Deferred <==> applied < desired && !permits_attempt)
    &&& match action {
        ConnectionMaintenance::Fresh { desired: next, origin: selected } =>
            next == desired && selected == origin && applied < desired && permits_attempt,
        _ => true,
    }
}

}
