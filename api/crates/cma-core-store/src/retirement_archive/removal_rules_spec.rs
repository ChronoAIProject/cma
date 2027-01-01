verus! {

pub open spec fn retirement_done_rule(
    lease: Option<(MajorOpKind, &str)>, operation: &str, status: SandboxStatus, done: bool,
) -> bool {
    done == (status is Retired
        && (lease matches Some((kind, held)) && kind is RetireSandbox && held@ == operation@))
}

pub open spec fn retention_over_rule(now_ms: Option<i64>, deadline_ms: i64, over: bool) -> bool {
    over == (now_ms matches Some(now) ==> deadline_ms <= now)
}

pub open spec fn same_retirement(stored: RetirementEnd<'_>, sent: RetirementEnd<'_>) -> bool {
    &&& stored.sandbox@ == sent.sandbox@
    &&& stored.owner@ == sent.owner@
    &&& stored.operation@ == sent.operation@
    &&& stored.fence == sent.fence
}

pub open spec fn retirement_confirmed_rule(
    status: SandboxStatus, stored: RetirementEnd<'_>, sent: RetirementEnd<'_>,
    deadlines: (Option<&str>, &str), stands: bool,
) -> bool {
    stands == (status is Retired && same_retirement(stored, sent)
        && (deadlines.0 matches Some(deadline) && deadline@ == deadlines.1@))
}

}
