verus! {

pub open spec fn key_scopes_rule(
    stream: &str,
    epoch: &str,
    first_revision: u64,
    transaction: &str,
    source_revision: u64,
    result: (KeyScope<'_>, KeyScope<'_>),
) -> bool {
    let (opening, window) = result;
    &&& opening.resource_id@ == stream@ && window.resource_id@ == stream@
    &&& opening.operation_id@ == epoch@
    &&& opening.revision == first_revision
    &&& window.operation_id@ == transaction@
    &&& window.revision == source_revision
}

pub open spec fn key_target_rule(
    kind: AllocatedIdKind,
    result: (&'static str, Option<u64>),
) -> bool {
    let (label, coordinate) = result;
    &&& (kind is Opening ==> label@ == "allocated-opening"@ && coordinate.is_none())
    &&& (kind matches AllocatedIdKind::Usage(part) ==> label@ == "allocated-usage"@ && coordinate == Some(part))
    &&& (kind matches AllocatedIdKind::Fact(part) ==> label@ == "allocated-fact"@ && coordinate == Some(part))
}

}
