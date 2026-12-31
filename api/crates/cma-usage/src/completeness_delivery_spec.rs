verus! {

pub open spec fn first_difference_rule(left: &[u8], right: &[u8], result: Option<usize>) -> bool {
    let a = left@;
    let b = right@;
    match result {
        None => a =~= b,
        Some(index) => {
            &&& !(a =~= b)
            &&& index <= a.len() && index <= b.len()
            &&& forall|i: int| 0 <= i < index ==> #[trigger] a[i] == b[i]
            &&& if index < a.len() && index < b.len() {
                a[index as int] != b[index as int]
            } else { a.len() != b.len() }
        },
    }
}

pub open spec fn claim_statement_rule(held: bool, pending: Option<&str>, id: &str, claimed: bool) -> bool {
    claimed == (!held && match pending {
        None => true,
        Some(pending_id) => pending_id@ == id@,
    })
}

pub open spec fn frozen_statement_rule(
    request: StatementIdentity<'_>, stored: FrozenStatement<'_>, result: Option<&[u8]>,
) -> bool {
    let identity_matches = request.id@ =~= stored.identity.id@ && request.namespace@ =~= stored.identity.namespace@;
    let encoding_matches = stored.digest@ =~= stored.computed_digest@ && stored.canonical@ =~= stored.encoded@;
    match result {
        Some(bytes) => identity_matches && encoding_matches && bytes@ =~= stored.canonical@,
        None => !identity_matches || !encoding_matches,
    }
}

pub open spec fn delivery_disposition_rule(outcome: StatementDelivery, result: StatementDisposition) -> bool {
    match result {
        StatementDisposition::Accept => outcome is Accepted,
        StatementDisposition::Retry => outcome is Retry,
        StatementDisposition::WaitForPredecessor => outcome is Prerequisite,
        StatementDisposition::HoldStatement => outcome is Invalid,
        StatementDisposition::HoldStream => outcome is Conflict,
    }
}

}
