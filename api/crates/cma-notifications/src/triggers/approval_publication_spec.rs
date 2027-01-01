verus! {
use cma_types::content_digest::order::ordered_permutation;

pub open spec fn approval_change_supersedes(key: &str, change: ApprovalChange<'_>) -> bool {
    match change {
        ApprovalChange::Request(next) | ApprovalChange::Resolved(next) => key@ == next@,
        ApprovalChange::Reset => true,
        ApprovalChange::Other => false,
    }
}

pub open spec fn outstanding_publication_request(changes: Seq<ApprovalChange<'_>>, index: int) -> bool {
    changes[index] matches ApprovalChange::Request(key)
        && forall |j: int| index < j < changes.len() ==>
            !approval_change_supersedes(key, #[trigger] changes[j])
}

pub open spec fn pending_publication_prefix<'a>(
    changes: Seq<ApprovalChange<'a>>, end: int,
) -> Seq<(&'a str, usize)>
    decreases end
{
    if end <= 0 {
        Seq::empty()
    } else {
        let index = end - 1;
        let previous = pending_publication_prefix(changes, index);
        if let ApprovalChange::Request(key) = changes[index] {
            if outstanding_publication_request(changes, index) {
                previous.push((key, index as usize))
            } else { previous }
        } else { previous }
    }
}

pub open spec fn pending_publication_requests_rule<'a>(
    changes: Seq<ApprovalChange<'a>>, result: Seq<(&'a str, usize)>,
) -> bool {
    ordered_permutation(pending_publication_prefix(changes, changes.len() as int), result)
}
}
