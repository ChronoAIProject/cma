use cma_core_store::sandbox_storage::retirement_child_close::rules::*;
use vstd::prelude::*;

verus! {
    fn columns<'a>(owner: &'a str, sandbox: &'a str, id: &'a u8, record: &'a u8) -> (child: ChildColumns<'a, u8>)
        ensures
            child.owner == Some(owner), child.record_owner == Some(owner), child.sandbox == Some(sandbox),
            child.id == (Some(id), Some(record)), child.status == (Some(id), Some(id)), child.revision == (None::<&u8>, None::<&u8>),
    {
        ChildColumns { owner: Some(owner), record_owner: Some(owner), sandbox: Some(sandbox), id: (Some(id), Some(record)), status: (Some(id), Some(id)), revision: (None, None) }
    }

    pub fn a_column_names_only_its_text() {
        proof {
            reveal_strlit("b1");
            reveal_strlit("b2");
            assert("b1"@[1] != "b2"@[1]);
        }
        let own = column_names(Some("b1"), "b1");
        let foreign = column_names(Some("b2"), "b1");
        let missing = column_names(None, "b1");
        assert(own && !foreign && !missing); // checks column_text_rule with retirement_child_close_client::a_column_names_only_its_text in retirement_child_close::a_column_names_only_its_text
    }

    pub fn both_sides_agree_or_are_missing() {
        let same = |left: &u8, right: &u8| -> (equal: bool) ensures equal == (*left == *right) { *left == *right };
        let equal = sides_agree((Some(&3u8), Some(&3u8)), same);
        let moved = sides_agree((Some(&3u8), Some(&4u8)), same);
        let missing = sides_agree((None::<&u8>, None::<&u8>), same);
        let unstored = sides_agree((None::<&u8>, Some(&3u8)), same);
        let unrecorded = sides_agree((Some(&3u8), None::<&u8>), same);
        assert(equal && !moved && missing && !unstored && !unrecorded); // checks column_agrees_rule with retirement_child_close_client::both_sides_agree_or_are_missing in retirement_child_close::both_sides_agree_or_are_missing
    }

    pub fn only_an_exact_child_gets_the_next_revision<'a>(owner: &'a str, sandbox: &'a str) {
        let same = |left: &u8, right: &u8| -> (equal: bool) ensures equal == (*left == *right) { *left == *right };
        let kept = retired_child(columns(owner, sandbox, &3, &3), Ok::<i64, u8>(6), owner, sandbox, same);
        let moved = retired_child(columns(owner, sandbox, &3, &4), Ok::<i64, u8>(6), owner, sandbox, same);
        let last = retired_child(columns(owner, sandbox, &3, &3), Ok::<i64, u8>(i64::MAX), owner, sandbox, same);
        let text = retired_child(columns(owner, sandbox, &3, &3), Err::<i64, u8>(9), owner, sandbox, same);
        assert(kept == RetiredChild::<u8>::Next(7) && moved is Disagrees && last is Overflow && text is Unreadable); // checks retired_child_rule with retirement_child_close_client::only_an_exact_child_gets_the_next_revision in retirement_child_close::only_an_exact_child_gets_the_next_revision
    }

    /// The same inputs have one answer.
    proof fn agrees_has_one_answer<T, F: Fn(&T, &T) -> bool>(
        columns: (Option<&T>, Option<&T>), same: F, one: bool, other: bool,
    )
        requires
            one_child_answer(same),
            one == column_agrees(columns, same),
            other == column_agrees(columns, same),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn retired_child_has_one_answer<T, E, F: Fn(&T, &T) -> bool + Copy>(
        child: ChildColumns<'_, T>, revision: Result<i64, E>, owner: &str, sandbox: &str, same: F, one: RetiredChild<E>, other: RetiredChild<E>,
    )
        requires
            one_child_answer(same),
            retired_child_rule(child, revision, owner, sandbox, same, one),
            retired_child_rule(child, revision, owner, sandbox, same, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn sides_agree_has_one_answer<T, F: Fn(&T, &T) -> bool>(
        columns: (Option<&T>, Option<&T>), same: F, one: bool, other: bool,
    )
        requires
            one_child_answer(same),
            column_agrees_rule(columns, same, one),
            column_agrees_rule(columns, same, other),
        ensures
            one == other,
    {
    }
}
