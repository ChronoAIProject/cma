// The exact custody of a failed startup.

verus! {

pub open spec fn startup_failure_custody_rule(claimed: bool, pinned: Option<bool>, custody: FailureCustody) -> bool {
    &&& custody is Held ==> claimed && pinned == Some(true)
    &&& custody is PinParents ==> claimed && pinned is None
    &&& custody is Superseded ==> !claimed || pinned == Some(false)
}

}
