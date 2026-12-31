verus! {

pub open spec fn consent_floor_readable(floor: u64, result: bool) -> bool {
    result <==> floor > 0
}

pub open spec fn consent_row_exact(check: ConsentRowCheck, result: bool) -> bool {
    result <==> match check {
        ConsentRowCheck::Custody { same_owner, same_sandbox } => same_owner && same_sandbox,
        ConsentRowCheck::Scope { same_services, stored_floor, current_floor } =>
            same_services && stored_floor == Some(current_floor),
        ConsentRowCheck::Links { repeated_parent, duplicate_id } => !(repeated_parent || duplicate_id),
    }
}

pub open spec fn parent_in_range(parents: Seq<Option<usize>>, index: int) -> bool {
    parents[index] is None || parents[index]->Some_0 < parents.len()
}

pub open spec fn valid_parent_indices(parents: Seq<Option<usize>>) -> bool {
    forall |i: int| 0 <= i < parents.len() ==> #[trigger] parent_in_range(parents, i)
}

pub open spec fn referenced_before(parents: Seq<Option<usize>>, node: int, end: int) -> bool {
    exists |i: int| 0 <= i < end && parents[i] is Some && parents[i]->Some_0 == node
}

pub open spec fn can_be_leaf(parents: Seq<Option<usize>>, node: int) -> bool {
    0 <= node < parents.len() && !referenced_before(parents, node, parents.len() as int)
}

pub open spec fn unique_leaf(parents: Seq<Option<usize>>, node: int) -> bool {
    can_be_leaf(parents, node)
        && (forall |i: int| #[trigger] can_be_leaf(parents, i) ==> i == node)
}

pub open spec fn chain_covers(parents: Seq<Option<usize>>, node: int, length: nat) -> bool
    decreases length
{
    length > 0 && 0 <= node < parents.len() && match parents[node] {
        None => length == 1,
        Some(parent) => chain_covers(parents, parent as int, (length - 1) as nat),
    }
}

pub open spec fn eligible_consent_leaf(parents: Seq<Option<usize>>, node: int) -> bool {
    valid_parent_indices(parents)
        && unique_leaf(parents, node)
        && chain_covers(parents, node, parents.len())
}

pub open spec fn consent_leaf_selection(
    parents: Seq<Option<usize>>,
    result: Result<Option<usize>, ()>,
) -> bool {
    if parents.len() == 0 {
        result == Ok(None)
    } else {
        match result {
            Ok(Some(leaf)) => eligible_consent_leaf(parents, leaf as int),
            Ok(None) => false,
            Err(()) => !(exists |i: int| #[trigger] eligible_consent_leaf(parents, i)),
        }
    }
}

}
