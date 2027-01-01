use cma_sandbox_domain::agent_work::effect_retirement::{
    retain_runtime_cleanup, retain_runtime_receipts, retire_runtime_records,
};
use cma_sandbox_domain::agent_work::{AgentCleanupDebt, AgentWorkReceipt};
use vstd::prelude::*;

verus! {

pub fn check_retired_receipts(receipts: &mut Vec<AgentWorkReceipt>)
    requires old(receipts)@.len() == 1, old(receipts)@[0].effect is OpenConversation,
{
    let ghost original = receipts@;
    retain_runtime_receipts(receipts, true);
    proof {
        let empty = Seq::<AgentWorkReceipt>::empty();
        assert(empty.push(original[0]) =~= original);
        empty.lemma_filter_push(original[0], |row: AgentWorkReceipt| !(row.effect is OpenConversation));
    }
    assert(receipts@.len() == 0); // checks retired_receipts_rule with work_effect_retirement_client::check_retired_receipts in ordinary_work_facts::runtime_effect_retirement_retains_exact_non_open_rows_only_with_home
}

pub fn check_retired_cleanup(cleanup: &mut Vec<AgentCleanupDebt>)
    requires old(cleanup)@.len() == 1, old(cleanup)@[0].effect is OpenConversation,
{
    let ghost original = cleanup@;
    retain_runtime_cleanup(cleanup, true);
    proof {
        let empty = Seq::<AgentCleanupDebt>::empty();
        assert(empty.push(original[0]) =~= original);
        empty.lemma_filter_push(original[0], |row: AgentCleanupDebt| !(row.effect is OpenConversation));
    }
    assert(cleanup@.len() == 0); // checks retired_cleanup_rule with work_effect_retirement_client::check_retired_cleanup in ordinary_work_facts::runtime_effect_retirement_retains_exact_non_open_rows_only_with_home
}

pub fn check_retire_runtime_records() {
    let mut open = Some(1u64);
    let mut receipts = Vec::new();
    let mut cleanup = Vec::new();
    retire_runtime_records(&mut open, &mut receipts, &mut cleanup, true);
    assert(open is None); // checks retire_runtime_effects_rule with work_effect_retirement_client::check_retire_runtime_records in ordinary_work_facts::runtime_effect_retirement_retains_exact_non_open_rows_only_with_home
}

}
