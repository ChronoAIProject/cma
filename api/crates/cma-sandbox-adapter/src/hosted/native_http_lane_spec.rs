verus! {

pub open spec fn native_idle_borrow_rule(left: NativeHttpLane, right: NativeHttpLane, renewal: bool, allowed: bool) -> bool {
    allowed <==> (left is Control && right is Status || left is Status && right is Control)
        || (left is Ownership && (right is Control || right is Status))
        || (!renewal && (left is Control || left is Status) && right is Ownership)
}

}
