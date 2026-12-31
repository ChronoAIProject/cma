use super::{AgentCleanupDebt, AgentEffect, AgentWorkReceipt};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("effect_retirement_spec.rs");

/// Keep the non-Open receipts in their original order while Home is retained.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures retired_receipts_rule(
    old(rows)@, final(rows)@, retained_home
)))]
pub fn retain_runtime_receipts(rows: &mut Vec<AgentWorkReceipt>, retained_home: bool) {
    if !retained_home {
        rows.clear();
        return;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost original = rows@; }
    let mut read = 0;
    let mut write = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            write <= read <= rows.len(), rows.len() == original.len(),
            rows@.take(write as int) == original.take(read as int).filter(|row: AgentWorkReceipt| !(row.effect is OpenConversation)),
            forall|i: int| read <= i < rows.len() ==> (#[trigger] rows@[i]) == original[i],
        decreases rows.len() - read,
    ))]
    while read < rows.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost before = rows@; }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(rows@[read as int] == original[read as int]); }
        if rows[read].effect as u8 != AgentEffect::OpenConversation as u8 {
            rows.as_mut_slice().swap(write, read);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(rows@.take(write as int + 1) =~= before.take(write as int).push(original[read as int]));
            }
            write += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall|i: int| read < i < rows.len() implies #[trigger] rows@[i] == original[i] by {
                assert(rows@[i] == before[i]);
            }
            assert(original.take(read as int + 1) =~= original.take(read as int).push(original[read as int]));
            original.take(read as int).lemma_filter_push(original[read as int], |row: AgentWorkReceipt| !(row.effect is OpenConversation));
        }
        read += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(original.take(read as int) =~= original);
        assert(rows@.take(write as int) == rows@.subrange(0, write as int));
    }
    rows.truncate(write);
}

/// Keep the non-Open cleanup in their original order while Home is retained.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures retired_cleanup_rule(
    old(rows)@, final(rows)@, retained_home
)))]
pub fn retain_runtime_cleanup(rows: &mut Vec<AgentCleanupDebt>, retained_home: bool) {
    if !retained_home {
        rows.clear();
        return;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost original = rows@; }
    let mut read = 0;
    let mut write = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            write <= read <= rows.len(), rows.len() == original.len(),
            rows@.take(write as int) == original.take(read as int).filter(|row: AgentCleanupDebt| !(row.effect is OpenConversation)),
            forall|i: int| read <= i < rows.len() ==> (#[trigger] rows@[i]) == original[i],
        decreases rows.len() - read,
    ))]
    while read < rows.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost before = rows@; }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(rows@[read as int] == original[read as int]); }
        if rows[read].effect as u8 != AgentEffect::OpenConversation as u8 {
            rows.as_mut_slice().swap(write, read);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(rows@.take(write as int + 1) =~= before.take(write as int).push(original[read as int]));
            }
            write += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall|i: int| read < i < rows.len() implies #[trigger] rows@[i] == original[i] by {
                assert(rows@[i] == before[i]);
            }
            assert(original.take(read as int + 1) =~= original.take(read as int).push(original[read as int]));
            original.take(read as int).lemma_filter_push(original[read as int], |row: AgentCleanupDebt| !(row.effect is OpenConversation));
        }
        read += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(original.take(read as int) =~= original);
        assert(rows@.take(write as int) == rows@.subrange(0, write as int));
    }
    rows.truncate(write);
}

/// Clear the original Open receipt and preserve only live Home recovery evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures retire_runtime_effects_rule(
    final(original_open), old(receipts)@, final(receipts)@, old(cleanup)@, final(cleanup)@, retained_home
)))]
pub fn retire_runtime_records<Open>(
    original_open: &mut Option<Open>,
    receipts: &mut Vec<AgentWorkReceipt>,
    cleanup: &mut Vec<AgentCleanupDebt>,
    retained_home: bool,
) {
    *original_open = None;
    retain_runtime_receipts(receipts, retained_home);
    retain_runtime_cleanup(cleanup, retained_home);
}
