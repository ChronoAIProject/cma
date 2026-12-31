verus! {

pub open spec fn repository_profile_rule(behavior: LifecycleBehavior, uses: bool) -> bool {
    uses <==> !(behavior is Legacy)
}

} // verus!
