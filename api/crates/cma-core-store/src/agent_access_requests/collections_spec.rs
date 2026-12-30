use vstd::prelude::proof;

verus! {

pub open spec fn list_covers_prefix(values: Seq<&str>, end: usize) -> bool {
    end <= values.len()
}

pub open spec fn text_in_prefix(values: Seq<&str>, end: usize, target: &str, found: bool) -> bool {
    found <==> exists |i: int| 0 <= i < end && values[i]@ == target@
}

pub open spec fn historical_command_matches(previous: Seq<&str>, active: Option<&str>, i: int) -> bool {
    let id = previous[i]@;
    &&& id.len() > 0
    &&& (active.is_some() ==> active.unwrap()@ != id)
    &&& forall |j: int| 0 <= j < i ==> previous[j]@ != id
}

pub open spec fn command_history_matches(previous: Seq<&str>, active: Option<&str>, valid: bool) -> bool {
    valid <==> (forall |i: int| 0 <= i < previous.len() ==> #[trigger] historical_command_matches(previous, active, i))
}

pub open spec fn approval_key_hash_width(bytes: usize, valid: bool) -> bool {
    valid <==> bytes == 64
}

pub open spec fn same_prefix(left: Seq<u8>, right: Seq<u8>, end: int) -> bool {
    forall |i: int| 0 <= i < end ==> left[i] == right[i]
}

pub open spec fn first_divergence(left: Seq<u8>, right: Seq<u8>, i: int) -> bool {
    &&& 0 <= i < left.len() && i < right.len()
    &&& same_prefix(left, right, i)
    &&& left[i] != right[i]
}

pub open spec fn byte_order_matches(left: Seq<u8>, right: Seq<u8>, before: bool) -> bool {
    before <==> {
        ||| left.len() < right.len() && same_prefix(left, right, left.len() as int)
        ||| exists |i: int| first_divergence(left, right, i) && left[i] < right[i]
    }
}

pub open spec fn in_service_order(services: Seq<&[u8]>, i: int) -> bool {
    byte_order_matches(services[i - 1]@, services[i]@, true)
}

pub open spec fn service_order_matches(services: Seq<&[u8]>, sorted: bool) -> bool {
    sorted <==> (forall |i: int| 1 <= i < services.len()
        ==> #[trigger] in_service_order(services, i))
}

pub open spec fn retained_service(proposed: Seq<&str>, services: Seq<&str>, i: int) -> bool {
    exists |j: int| 0 <= j < services.len() && proposed[i]@ == services[j]@
}

pub open spec fn approval_retains_proposed_services(
    proposed: Seq<&str>, services: Seq<&str>, covered: bool,
) -> bool {
    covered <==> (forall |i: int| 0 <= i < proposed.len() ==> #[trigger] retained_service(proposed, services, i))
}

}
