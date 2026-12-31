use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn evidence_writable_rule(status: i64, result: bool) -> bool {
    result <==> 0 < status < 2
}

pub open spec fn refusal_permit_rule(action: &str, operation: &str, expected: &str, result: bool) -> bool {
    result <==> (action@,operation@) == ("open_agent_complete"@,expected@)
}

pub open spec fn opening_receipt_rule(action: &str, status: i64, result: bool) -> bool {
    result <==> (action@ == "open_agent_complete"@ && (status == 1 || status == 3))
}

pub open spec fn observation_fence_rule(child: u64, origin: u64, result: u64) -> bool {
    &&& child <= result && origin <= result
    &&& (result == child || result == origin)
}

pub open spec fn observed_workspace_rule(current: Option<(i64, i64)>, result: i64) -> bool {
    let value = current.unwrap_or((0, 0));
    let offset = value.0 as int - result;
    &&& 0 <= offset <= 1
    &&& (offset == 1 <==> value.1 == 1 && value.0 > 0)
}

pub open spec fn evidence_store_rule(captured: &str, current: &str, result: bool) -> bool {
    result <==> captured@ == current@
}

pub open spec fn sandbox_advanced_rule(captured: i64, current: i64, result: bool) -> bool {
    result <==> current as int - captured > 0
}

pub open spec fn last_admission_rule(rank: i64, admissions: i64, result: bool) -> bool {
    result <==> rank as int - admissions == 0
}

pub open spec fn completion_witness_rule(ranks: &[i64], completions: i64, result: bool) -> bool {
    result <==> ((exists|i: int| 0 <= i < ranks@.len() && #[trigger] ranks@[i] == completions)
        && forall|i: int| 0 <= i < ranks@.len() ==> #[trigger] ranks@[i] <= completions)
}

pub open spec fn workspace_lineage_rule(
    recorded: (u64,u64,i64,i64,Option<i64>), stored: (u64,i64,i64,i64), upper: FenceLimit, result: bool,
) -> bool {
    let observed = (recorded.0, recorded.2, recorded.3, recorded.4);
    let authority = (stored.0, stored.1, stored.2, Some(stored.3));
    let bounded = match upper {
        FenceLimit::AgentSlot(end) => recorded.0 <= recorded.1 <= end,
        FenceLimit::Workspace(end) => recorded.1 <= end,
    };
    result <==> (observed == authority && bounded)
}

pub open spec fn purge_ceiling_rule(fenced: u64, upper: FenceLimit, result: bool) -> bool {
    result <==> match upper {
        FenceLimit::AgentSlot(max) => fenced <= max,
        FenceLimit::Workspace(_) => false,
    }
}

pub open spec fn refusal_limits_rule(value: FenceView<'_>, result: bool) -> bool {
    let positive = value.generation != 0 && value.admission_rank >= 1;
    let ordered = 1 <= value.originating_fence <= value.fenced_at;
    result <==> (positive && ordered && !(value.sandbox_barrier < 0 || value.workspace_barrier < 0))
}

pub open spec fn coordinate_lengths_rule(workspace: &[u8], slot: &[u8], result: bool) -> bool {
    result <==> (1 <= workspace@.len() <= 256 && 1 <= slot@.len() <= 256)
}

pub open spec fn operation_digest_rule(bytes: &[u8], result: bool) -> bool {
    result <==> crate::enforcement::lowercase_hex(bytes@, 64)
}

pub open spec fn capture_scope_rule(scope: Scope<'_>, workspace: &str, slot: &str, result: Capture) -> bool {
    let (paired, parent) = match scope {
        Scope::Slot(w, s) => ((w@, s@) == (workspace@, slot@), false),
        Scope::Workspace(w) => (false, w@ == workspace@),
        Scope::Other => (false, false),
    };
    &&& (result is Slot <==> paired)
    &&& (result is Workspace <==> parent)
    &&& (result is Refuse <==> !(paired || parent))
}

}
