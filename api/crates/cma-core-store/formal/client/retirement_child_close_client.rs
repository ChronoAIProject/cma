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

    pub fn only_an_exact_child_gets_the_next_revision<'a>(owner: &'a str, sandbox: &'a str) {
        let same = |left: &u8, right: &u8| -> (equal: bool) ensures equal == (*left == *right) { *left == *right };
        let kept = retired_child(columns(owner, sandbox, &3, &3), Ok::<i64, u8>(6), owner, sandbox, same);
        let moved = retired_child(columns(owner, sandbox, &3, &4), Ok::<i64, u8>(6), owner, sandbox, same);
        let last = retired_child(columns(owner, sandbox, &3, &3), Ok::<i64, u8>(i64::MAX), owner, sandbox, same);
        let text = retired_child(columns(owner, sandbox, &3, &3), Err::<i64, u8>(9), owner, sandbox, same);
        assert(kept == RetiredChild::<u8>::Next(7) && moved is Disagrees && last is Overflow && text is Unreadable); // checks retired_child_rule with retirement_child_close_client::only_an_exact_child_gets_the_next_revision in retirement_child_close::only_an_exact_child_gets_the_next_revision
    }
}
