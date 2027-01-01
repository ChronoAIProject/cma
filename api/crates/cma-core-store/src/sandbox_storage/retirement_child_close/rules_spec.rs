verus! {
/// The comparison never calls one pair both equal and different.
#[verifier::prophetic]
pub open spec fn one_child_answer<T, F: Fn(&T, &T) -> bool>(same: F) -> bool {
    forall|left: &T, right: &T| !(#[trigger] same.ensures((left, right), true) && #[trigger] same.ensures((left, right), false))
}

pub open spec fn names_text(stored: Option<&str>, expected: &str) -> bool {
    stored is Some && stored->0@ == expected@
}

pub open spec fn column_text_rule(stored: Option<&str>, expected: &str, named: bool) -> bool {
    named == names_text(stored, expected)
}

/// Both sides are missing, or the comparison calls them equal.
#[verifier::prophetic]
pub open spec fn column_agrees<T, F: Fn(&T, &T) -> bool>(columns: (Option<&T>, Option<&T>), same: F) -> bool {
    match columns {
        (Some(column), Some(record)) => same.ensures((column, record), true),
        (None, None) => true,
        _ => false,
    }
}

#[verifier::prophetic]
pub open spec fn column_agrees_rule<T, F: Fn(&T, &T) -> bool>(columns: (Option<&T>, Option<&T>), same: F, agrees: bool) -> bool {
    agrees == column_agrees(columns, same)
}

#[verifier::prophetic]
pub open spec fn retired_child_rule<T, E, F: Fn(&T, &T) -> bool>(child: ChildColumns<'_, T>, revision: Result<i64, E>, owner: &str, sandbox: &str, same: F, end: RetiredChild<E>) -> bool {
    let named = names_text(child.owner, owner) && names_text(child.record_owner, owner) && names_text(child.sandbox, sandbox);
    let equal = column_agrees(child.id, same) && column_agrees(child.status, same) && column_agrees(child.revision, same);
    match end {
        RetiredChild::Disagrees => !named || !equal,
        RetiredChild::Unreadable(error) => named && equal && revision == Err::<i64, E>(error),
        RetiredChild::Overflow => named && equal && revision == Ok::<i64, E>(i64::MAX),
        RetiredChild::Next(next) => named && equal && revision is Ok && next == revision->Ok_0 + 1,
    }
}
}
