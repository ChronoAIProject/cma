verus! {

pub open spec fn custody_permissions_rule(
    count: usize,
    first: Option<&str>,
    second: Option<&str>,
    writer: bool,
    allowed: bool,
) -> bool {
    let object = if writer { "storage.objects.create" } else { "storage.objects.get" };
    allowed == (
        count == 2
        && first.is_some()
        && second.is_some()
        && (first->Some_0@ == "storage.buckets.get"@ || second->Some_0@ == "storage.buckets.get"@)
        && (first->Some_0@ == object@ || second->Some_0@ == object@)
    )
}

}
