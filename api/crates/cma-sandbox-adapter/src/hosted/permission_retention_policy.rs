//! Retain only the active permission scope, exact first intent and preferred response.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("permission_retention_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionIntent {
    Allow,
    Deny,
    Abort,
}

#[cfg_attr(verus_keep_ghost, verus_spec(code => ensures permission_intent_code_rule(intent, code)))]
pub fn permission_intent_code(intent: PermissionIntent) -> u8 {
    match intent {
        PermissionIntent::Allow => 1,
        PermissionIntent::Deny => 2,
        PermissionIntent::Abort => 3,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures permission_selected_rule(code, selected)))]
pub fn permission_is_selected(code: u8) -> bool {
    code != 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures permission_finish_scope_rule(active, matching, allowed)))]
pub fn permission_finish_allowed(active: bool, matching: Option<bool>) -> bool {
    !active || matches!(matching, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_spec(available => ensures permission_table_capacity_rule(entries, limit, available)))]
pub fn permission_table_available(entries: usize, limit: usize) -> bool {
    entries != limit
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionChoice {
    AllowOnce,
    AllowAlways,
    RejectOnce,
    RejectAlways,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(rank => ensures permission_choice_rank_rule(code, choice, rank)))]
pub fn permission_choice_rank(code: u8, choice: PermissionChoice) -> Option<u8> {
    use PermissionChoice::*;
    match (code, choice) {
        (1, AllowOnce) | (2, RejectOnce) => Some(0),
        (1, AllowAlways) | (2, RejectAlways) => Some(1),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures permission_choice_index_rule(code, rows@, selected)))]
pub fn permission_choice_index(code: u8, rows: &[PermissionChoice]) -> Option<usize> {
    let mut selected: Option<usize> = None;
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows@.len(),
            permission_choice_index_rule(code, rows@.take(index as int), selected),
        decreases rows@.len() - index,
    ))]
    while index < rows.len() {
        if let Some(rank) = permission_choice_rank(code, rows[index]) {
            if match selected {
                None => true,
                Some(old) => match permission_choice_rank(code, rows[old]) {
                    Some(previous) => rank < previous,
                    None => false,
                },
            } {
                selected = Some(index);
            }
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(index == rows@.len());
        assert(rows@.take(index as int) =~= rows@);
    }
    selected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionCallShape {
    Text(usize),
    Number,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(bytes => ensures permission_call_bytes_rule(shape, bytes)))]
pub fn permission_call_bytes(shape: PermissionCallShape) -> Option<usize> {
    match shape {
        PermissionCallShape::Text(bytes) if bytes <= 256 => Some(bytes),
        PermissionCallShape::Number => Some(256),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures permission_scope_matches_rule(retained@, current@, matches)))]
pub fn permission_scope_matches(retained: &[u8], current: &[u8]) -> bool {
    if retained.len() != current.len() {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant retained.len() == current.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] retained@[i] == current@[i],
    ))]
    for index in 0..retained.len() {
        if retained[index] != current[index] {
            return false;
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(retained@ =~= current@); }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures permission_table_bytes_rule(table, slots, slot, total)))]
pub fn permission_table_bytes(table: usize, slots: usize, slot: usize) -> Option<usize> {
    table.checked_add(128)?.checked_add(slots.checked_mul(slot)?)
}

#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures permission_entry_bytes_rule(entry, id, call, slot, options@, total)))]
pub fn permission_entry_bytes(
    entry: usize,
    id: usize,
    call: usize,
    slot: usize,
    options: &[usize],
) -> Option<usize> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
    proof fn permission_option_prefix_monotonic(options: Seq<usize>, from: nat, to: nat)
        requires from <= to <= options.len(),
        ensures permission_option_prefix(options, from) <= permission_option_prefix(options, to),
        decreases to - from,
    {
        if from < to {
            permission_option_prefix_monotonic(options, from, (to - 1) as nat);
            assert(permission_option_prefix(options, to)
                == permission_option_prefix(options, (to - 1) as nat) + options[to as int - 1]);
        }
    }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        permission_option_prefix_monotonic(options@, 0, options@.len());
        assert(permission_option_prefix(options@, 0) == 0);
        assert(options@.len() as int * slot as int >= 0) by (nonlinear_arith);
    }
    let mut total = entry.checked_add(128)?
        .checked_add(id)?
        .checked_add(call)?
        .checked_add(options.len().checked_mul(slot)?)?;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= options@.len(),
            total as int == permission_entry_base_view(entry, id, call, slot, options@.len())
                + permission_option_prefix(options@, index as nat),
        decreases options@.len() - index,
    ))]
    while index < options.len() {
        let next = total.checked_add(options[index]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(permission_option_prefix(options@, (index + 1) as nat)
                == permission_option_prefix(options@, index as nat) + options@[index as int]);
            if next is None {
                assert(permission_option_prefix(options@, options@.len())
                    >= permission_option_prefix(options@, (index + 1) as nat)) by {
                    permission_option_prefix_monotonic(options@, (index + 1) as nat, options@.len());
                }
            }
        }
        total = next?;
        index += 1;
    }
    Some(total)
}
