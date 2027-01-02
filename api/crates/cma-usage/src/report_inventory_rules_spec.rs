use cma_types::content_digest::order::lex_less;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn report_inventory_page_rule(
    principal: &str, admin: bool, requested_owner: Option<&str>, sandbox: Option<&str>,
    after: Option<&str>, plan: &Option<InventoryPage<'_>>,
) -> bool {
    let behind = match (sandbox, after) {
        (Some(target), Some(cursor)) => !lex_less(cursor.spec_bytes(), target.spec_bytes()),
        _ => false,
    };
    &&& plan.is_none() <==> behind
    &&& *plan matches Some(page) ==> {
        &&& page.owner == if admin { requested_owner } else { Some(principal) }
        &&& page.limit == 200
        &&& sandbox matches Some(target) ==> page.position == InventoryPosition::Exact(target)
        &&& sandbox.is_none() ==> (match after {
            Some(cursor) => page.position == InventoryPosition::After(cursor),
            None => page.position is EntireScope,
        })
    }
}

pub open spec fn report_inventory_conflict_rule(
    expected_id: &str, expected_owner: &str, live_id: &str, live_owner: &str, conflict: bool,
) -> bool {
    conflict <==> expected_id@ == live_id@ && expected_owner@ != live_owner@
}

pub open spec fn inventory_state_agrees(state: (&str, &str), live: (&str, &str)) -> bool {
    state.0@ != live.0@ || state.1@ == live.1@
}

pub open spec fn report_inventory_page_conflict_rule(
    states: Seq<(&str, &str)>, live: (&str, &str), conflict: bool,
) -> bool {
    !conflict <==> forall |i: int| 0 <= i < states.len() ==> inventory_state_agrees(#[trigger] states[i], live)
}

pub open spec fn report_inventory_owner_rule(retained: &str, live: &str, authorized: bool) -> bool {
    authorized <==> retained@ == live@
}

pub open spec fn report_inventory_authority_rule(id: &str, owner: &str, revision: u64, result: &InventoryAuthority<'_>) -> bool {
    &&& result.sandbox_id@ == id@
    &&& result.owner@ == owner@
    &&& result.revision == revision as i64
}

pub open spec fn inventory_bytes_at_rule(text: Seq<u8>, at: int, needle: Seq<u8>, matches_bytes: bool) -> bool {
    matches_bytes <==> (0 <= at && at + needle.len() <= text.len()
        && forall |i: int| 0 <= i < needle.len() ==> #[trigger] needle[i] == text[at + i])
}

pub open spec fn inventory_hex(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 70 || 97 <= byte <= 102
}

pub open spec fn inventory_displayable_id_rule(id: Seq<u8>, displayable: bool) -> bool {
    displayable <==> (id.len() == 36 && inventory_bytes_at_rule(id, 0, seq![115u8, 98u8, 120u8, 95u8], true)
        && forall |i: int| 4 <= i < id.len() ==> inventory_hex(#[trigger] id[i]))
}

pub open spec fn report_inventory_search_rule(id: Seq<u8>, folded_name: Seq<u8>, search: Seq<u8>, matched: bool) -> bool {
    matched <==> (inventory_bytes_at_rule(folded_name, 0, search, true)
        || inventory_bytes_at_rule(id, 0, search, true)
        || (inventory_displayable_id_rule(id, true)
            && (inventory_bytes_at_rule(id, 4, search, true)
                || (search.len() == 25 && inventory_bytes_at_rule(search, 14, seq![226u8, 128u8, 166u8], true)
                    && inventory_bytes_at_rule(id, 0, search.subrange(0, 14), true)
                    && inventory_bytes_at_rule(id, 28, search.subrange(17, 25), true)))))
}

pub open spec fn inventory_status_matches(known: &str, wanted: Option<&str>) -> bool {
    wanted matches Some(status) && status@ == known@
}

pub open spec fn report_inventory_status_filter_rule(known: Option<&str>, requested: Seq<Option<&str>>, selected: bool) -> bool {
    selected <==> (requested.len() == 0 || (known matches Some(status)
        && exists |i: int| 0 <= i < requested.len() && inventory_status_matches(status, #[trigger] requested[i])))
}

pub open spec fn report_inventory_runtime_rule(owner: &str, requested: Option<&str>, live: Option<InventoryRuntime<'_>>, allowed: bool) -> bool {
    &&& requested.is_none() ==> allowed
    &&& requested matches Some(wanted) ==> (allowed <==> (live matches Some(runtime) && runtime.owner@ == owner@
        && match runtime.current {
            Some(current) => current@ == wanted@,
            None => runtime.suspended matches Some(suspended) && suspended@ == wanted@,
        }))
}

pub open spec fn report_inventory_filters_rule(
    known: Option<&str>, statuses: Seq<Option<&str>>, owner: &str, runtime: Option<&str>,
    live: Option<InventoryRuntime<'_>>, id: Seq<u8>, name: Seq<u8>, search: Seq<u8>, matches: bool,
) -> bool {
    matches <==> (report_inventory_status_filter_rule(known, statuses, true)
        && report_inventory_runtime_rule(owner, runtime, live, true)
        && report_inventory_search_rule(id, name, search, true))
}

pub open spec fn report_observation_page_rule(after: Option<&str>, page: &ObservationPage<'_>) -> bool {
    &&& page.after == after
    &&& page.receipt@ == "record.lifecycle.home.receipt"@
    &&& page.released@ == "record.lifecycle.home.released"@
    &&& page.limit == 200
}

}
