use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn authority_format_rule(length: u64, result: bool) -> bool {
    result <==> length < 65537
}

pub open spec fn authority_stamp_rule(stored: (u32,&str,Option<u64>), sandbox: &str, generation: Option<u64>, result: bool) -> bool {
    result <==> stored.0 == 1 && stored.1@ == sandbox@ && stored.2 == generation
}

pub open spec fn authority_epoch_rule(fence: u64, result: bool) -> bool {
    result <==> fence > 0
}

pub open spec fn authority_kind_rule(stored: Disposition, actual: Disposition, result: bool) -> bool {
    result <==> (stored is Present <==> actual is Present)
}

pub open spec fn authority_order_rule(fence: u64, disposition: Disposition, result: (u64,bool)) -> bool {
    result.0 == fence && (result.1 <==> disposition is Absent)
}

pub open spec fn authority_retired_rule(latest: Disposition, incoming: Disposition, result: bool) -> bool {
    result <==> latest is Absent && incoming is Present
}

pub open spec fn authority_stale_rule(offered: u64, current: u64, result: bool) -> bool {
    result <==> !(offered >= current)
}

pub open spec fn skill_successor_rule(prior: Option<u64>, next: Option<u64>, previous_fence: u64, offered: u64, result: bool) -> bool {
    result <==> prior is Some && next is Some && next->Some_0 > prior->Some_0 && offered > previous_fence
}

pub open spec fn compare_latest_identity_rule(current: Disposition, incoming: Disposition, result: bool) -> bool {
    result <==> current is Present && incoming is Present
}

pub open spec fn same_coordinate_rule(stored: (u64,Disposition), incoming: (u64,Disposition), result: bool) -> bool {
    result <==> stored.0 == incoming.0 && (stored.1 is Present <==> incoming.1 is Present)
}

pub open spec fn retires_before_rule(first_absent: u64, present: u64, result: bool) -> bool {
    result <==> !(first_absent < present)
}

pub open spec fn retains_incarnation_rule(incarnation: Option<u64>, result: Option<u64>) -> bool {
    (result is Some <==> incarnation is Some && incarnation->Some_0 > 1) && (result is Some ==> result == incarnation)
}

pub open spec fn removed_home_rule(resource: Resource<'_>, owner: &str, disposition: Disposition, result: bool) -> bool {
    result <==> disposition is Absent && (match resource { Resource::Home(id) => id@ == owner@, _ => false })
}

pub open spec fn advance_history_rule(a: Option<u64>, b: Option<u64>, earlier: u64, later: u64, result: bool) -> bool {
    result <==> a is Some && b is Some && a->Some_0 < b->Some_0 && earlier < later
}
}
