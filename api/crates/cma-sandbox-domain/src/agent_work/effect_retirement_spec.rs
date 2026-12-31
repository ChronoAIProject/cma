verus! {

pub open spec fn retired_receipts_rule(
    original: Seq<AgentWorkReceipt>, result: Seq<AgentWorkReceipt>, retained_home: bool,
) -> bool {
    result == if retained_home {
        original.filter(|row: AgentWorkReceipt| !(row.effect is OpenConversation))
    } else {
        Seq::empty()
    }
}

pub open spec fn retired_cleanup_rule(
    original: Seq<AgentCleanupDebt>, result: Seq<AgentCleanupDebt>, retained_home: bool,
) -> bool {
    result == if retained_home {
        original.filter(|row: AgentCleanupDebt| !(row.effect is OpenConversation))
    } else {
        Seq::empty()
    }
}

pub open spec fn retire_runtime_effects_rule<Open>(
    original_open: &Option<Open>,
    prior_receipts: Seq<AgentWorkReceipt>, receipts: Seq<AgentWorkReceipt>,
    prior_cleanup: Seq<AgentCleanupDebt>, cleanup: Seq<AgentCleanupDebt>,
    retained_home: bool,
) -> bool {
    &&& original_open is None
    &&& retired_receipts_rule(prior_receipts, receipts, retained_home)
    &&& retired_cleanup_rule(prior_cleanup, cleanup, retained_home)
}

}
