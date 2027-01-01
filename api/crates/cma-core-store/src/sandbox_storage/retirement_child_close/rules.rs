//! Pure decisions of the children that a Sandbox retirement closes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The columns of one child beside the same values in its record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ChildColumns<'a, T> {
    pub owner: Option<&'a str>,
    pub record_owner: Option<&'a str>,
    pub sandbox: Option<&'a str>,
    pub id: (Option<&'a T>, Option<&'a T>),
    pub status: (Option<&'a T>, Option<&'a T>),
    pub revision: (Option<&'a T>, Option<&'a T>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetiredChild<E> {
    /// Another parent, or a column that differs from its record.
    Disagrees,
    /// The revision is no BSON integer of the stored width.
    Unreadable(E),
    Overflow,
    /// The revision after the retirement.
    Next(i64),
}

/// Rule — A column names a text only when it is stored and equal to it.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures column_text_rule(stored, expected, named)))]
pub fn column_names(stored: Option<&str>, expected: &str) -> bool {
    match stored {
        Some(stored) => stored == expected,
        None => false,
    }
}

/// Rule — A column agrees with its record when both are missing or when the comparison calls them equal.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees =>
    requires forall |left: &T, right: &T| #[trigger] same.requires((left, right)), one_child_answer(same),
    ensures column_agrees_rule(columns, same, agrees)
))]
pub fn sides_agree<T, F: Fn(&T, &T) -> bool>(columns: (Option<&T>, Option<&T>), same: F) -> bool {
    match columns {
        (Some(column), Some(record)) => same(column, record),
        (None, None) => true,
        _ => false,
    }
}

/// Rule — A child is closed only when its columns and its record name the retired Sandbox and its owner, and when its identity, status and revision are equal on both sides. It then gets the next revision. The comparison has one answer for each pair.
#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    requires forall |left: &T, right: &T| #[trigger] same.requires((left, right)), one_child_answer(same),
    ensures retired_child_rule(child, revision, owner, sandbox, same, end)
))]
pub fn retired_child<T, E, F: Fn(&T, &T) -> bool + Copy>(
    child: ChildColumns<'_, T>,
    revision: Result<i64, E>,
    owner: &str,
    sandbox: &str,
    same: F,
) -> RetiredChild<E> {
    let named = column_names(child.owner, owner)
        && column_names(child.record_owner, owner)
        && column_names(child.sandbox, sandbox);
    let equal = sides_agree(child.id, same)
        && sides_agree(child.status, same)
        && sides_agree(child.revision, same);
    if !named || !equal {
        return RetiredChild::Disagrees;
    }
    match revision {
        Err(error) => RetiredChild::Unreadable(error),
        Ok(revision) => match revision.checked_add(1) {
            Some(next) => RetiredChild::Next(next),
            None => RetiredChild::Overflow,
        },
    }
}
