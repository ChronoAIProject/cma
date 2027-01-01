//! Owner-scoped report inventory pagination and retained authority.
use cma_types::content_digest::order::compare;
use std::cmp::Ordering;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_inventory_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InventoryPosition<'a> {
    EntireScope,
    After(&'a str),
    Exact(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InventoryPage<'a> {
    pub owner: Option<&'a str>,
    pub position: InventoryPosition<'a>,
    pub limit: u32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures report_inventory_page_rule(principal, admin, requested_owner, sandbox, after, &plan)))]
pub fn report_inventory_page<'a>(
    principal: &'a str,
    admin: bool,
    requested_owner: Option<&'a str>,
    sandbox: Option<&'a str>,
    after: Option<&'a str>,
) -> Option<InventoryPage<'a>> {
    let position = match (sandbox, after) {
        (Some(sandbox), Some(after)) => {
            let order = compare(after.as_bytes(), sandbox.as_bytes());
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn inventory_order_exact(left: Seq<u8>, right: Seq<u8>, order: Ordering)
                    requires cma_types::content_digest::order::cmp_rule(left, right, order),
                    ensures (order is Less) <==> lex_less(left, right),
                {
                    use cma_types::content_digest::order::{first_difference, symbol};
                    if lex_less(left, right) {
                        let i = choose |i:int| #[trigger] first_difference(left,right,i);
                        if order is Equal {
                            assert(symbol(left,i) == symbol(right,i));
                        } else if order is Greater {
                            let j = choose |j:int| #[trigger] first_difference(right,left,j);
                            if i < j {
                                assert(symbol(left,i) == symbol(right,i));
                            } else if j < i {
                                assert(symbol(left,j) == symbol(right,j));
                            }
                        }
                    }
                }
                inventory_order_exact(after.spec_bytes(), sandbox.spec_bytes(), order);
            }
            if !matches!(order, Ordering::Less) {
                return None;
            }
            InventoryPosition::Exact(sandbox)
        }
        (Some(sandbox), None) => InventoryPosition::Exact(sandbox),
        (None, Some(after)) => InventoryPosition::After(after),
        (None, None) => InventoryPosition::EntireScope,
    };
    Some(InventoryPage {
        owner: if admin {
            requested_owner
        } else {
            Some(principal)
        },
        position,
        limit: 200,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(conflict => ensures report_inventory_conflict_rule(expected_id, expected_owner, live_id, live_owner, conflict)))]
pub fn report_inventory_conflict(
    expected_id: &str,
    expected_owner: &str,
    live_id: &str,
    live_owner: &str,
) -> bool {
    expected_id == live_id && expected_owner != live_owner
}

#[cfg_attr(verus_keep_ghost, verus_spec(conflict => ensures report_inventory_page_conflict_rule(states@, live, conflict)))]
pub fn report_inventory_page_conflict(states: &[(&str, &str)], live: (&str, &str)) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= states.len(),
        forall |i: int| 0 <= i < index ==> inventory_state_agrees(#[trigger] states@[i], live),
        decreases states.len() - index
    ))]
    while index < states.len() {
        let state = states[index];
        if report_inventory_conflict(state.0, state.1, live.0, live.1) {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(authorized => ensures report_inventory_owner_rule(retained, live, authorized)))]
pub fn report_inventory_owner(retained: &str, live: &str) -> bool {
    retained == live
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InventoryAuthority<'a> {
    pub sandbox_id: &'a str,
    pub owner: &'a str,
    pub revision: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(authority => ensures report_inventory_authority_rule(id, owner, revision, &authority)))]
pub fn report_inventory_authority<'a>(
    id: &'a str,
    owner: &'a str,
    revision: u64,
) -> InventoryAuthority<'a> {
    InventoryAuthority {
        sandbox_id: id,
        owner,
        revision: revision as i64,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches_bytes => ensures inventory_bytes_at_rule(text@, at as int, needle@, matches_bytes)))]
pub fn inventory_bytes_at(text: &[u8], at: usize, needle: &[u8]) -> bool {
    if at > text.len() || needle.len() > text.len() - at {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= needle.len(), at <= text.len(), needle.len() <= text.len() - at,
        forall |i: int| 0 <= i < index ==> #[trigger] needle@[i] == text@[at as int + i],
        decreases needle.len() - index
    ))]
    while index < needle.len() {
        if needle[index] != text[at + index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_displayable_id_rule(id@, result)))]
pub fn inventory_displayable_id(id: &[u8]) -> bool {
    if id.len() != 36 || !inventory_bytes_at(id, 0, &[b's', b'b', b'x', b'_']) {
        return false;
    }
    let mut index = 4;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        4 <= index <= id.len(), id.len() == 36, inventory_bytes_at_rule(id@, 0, seq![115u8, 98u8, 120u8, 95u8], true),
        forall |i: int| 4 <= i < index ==> inventory_hex(#[trigger] id@[i]), decreases id.len() - index
    ))]
    while index < id.len() {
        let byte = id[index];
        if !(b'0' <= byte && byte <= b'9'
            || b'a' <= byte && byte <= b'f'
            || b'A' <= byte && byte <= b'F')
        {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures report_inventory_search_rule(id@, folded_name@, search@, matched)))]
pub fn report_inventory_search(id: &[u8], folded_name: &[u8], search: &[u8]) -> bool {
    if inventory_bytes_at(folded_name, 0, search) || inventory_bytes_at(id, 0, search) {
        return true;
    }
    if !inventory_displayable_id(id) {
        return false;
    }
    if inventory_bytes_at(id, 4, search) {
        return true;
    }
    if search.len() != 25 || !inventory_bytes_at(search, 14, &[0xe2, 0x80, 0xa6]) {
        return false;
    }
    let (prefix, _) = search.split_at(14);
    let (_, suffix) = search.split_at(17);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(prefix@ =~= search@.subrange(0, 14));
        assert(suffix@ =~= search@.subrange(17, 25));
    }
    inventory_bytes_at(id, 0, prefix) && inventory_bytes_at(id, 28, suffix)
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures report_inventory_status_filter_rule(known, requested@, selected)))]
pub fn report_inventory_status_filter(known: Option<&str>, requested: &[Option<&str>]) -> bool {
    if requested.is_empty() {
        return true;
    }
    let Some(rendered) = known else {
        return false;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= requested.len(),
        known == Some(rendered),
        forall |i: int| 0 <= i < index ==> !inventory_status_matches(rendered, #[trigger] requested@[i]),
        decreases requested.len() - index
    ))]
    while index < requested.len() {
        if matches!(requested[index], Some(wanted) if wanted == rendered) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(inventory_status_matches(rendered, requested@[index as int]));
                assert(exists |i: int| 0 <= i < requested.len()
                    && inventory_status_matches(rendered, #[trigger] requested@[i]));
            }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InventoryRuntime<'a> {
    pub owner: &'a str,
    pub current: Option<&'a str>,
    pub suspended: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures report_inventory_runtime_rule(owner, requested, live, allowed)))]
pub fn report_inventory_runtime(
    owner: &str,
    requested: Option<&str>,
    live: Option<InventoryRuntime<'_>>,
) -> bool {
    let Some(requested) = requested else {
        return true;
    };
    let Some(live) = live else {
        return false;
    };
    if !report_inventory_owner(owner, live.owner) {
        return false;
    }
    let version = match live.current {
        Some(current) => Some(current),
        None => live.suspended,
    };
    matches!(version, Some(version) if version == requested)
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures
    report_inventory_filters_rule(known, statuses@, owner, runtime, live, id@, name@, search@, matches)
))]
pub fn report_inventory_filters(
    known: Option<&str>,
    statuses: &[Option<&str>],
    owner: &str,
    runtime: Option<&str>,
    live: Option<InventoryRuntime<'_>>,
    id: &[u8],
    name: &[u8],
    search: &[u8],
) -> bool {
    report_inventory_status_filter(known, statuses)
        && report_inventory_runtime(owner, runtime, live)
        && report_inventory_search(id, name, search)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ObservationPage<'a> {
    pub after: Option<&'a str>,
    pub receipt: &'static str,
    pub released: &'static str,
    pub limit: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(page => ensures report_observation_page_rule(after, &page)))]
pub fn report_observation_page(after: Option<&str>) -> ObservationPage<'_> {
    ObservationPage {
        after,
        receipt: "record.lifecycle.home.receipt",
        released: "record.lifecycle.home.released",
        limit: 200,
    }
}
