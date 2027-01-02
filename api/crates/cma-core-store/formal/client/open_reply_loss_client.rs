use vstd::prelude::*;

use cma_core_store::sandbox_storage::open_reply_loss::rules::{open_reply_claim_ack, open_reply_claim_answer, open_reply_claim_plan, ClaimResponse};

verus! {

pub fn claim_plan_keeps_exact_sandbox(sandbox: &str) {
    let plan = open_reply_claim_plan(sandbox);
    let example = open_reply_claim_plan("sbx-example");
    assert(plan.sandbox.1@ == sandbox@ && example.sandbox.1@ == "sbx-example"@); // checks open_reply_claim_plan_rule with open_reply_loss_client::claim_plan_keeps_exact_sandbox in open_reply_loss::claim_uses_the_original_bson_guard_and_timeout
    assert(plan.sandbox.0@ == "_id"@ && plan.status.0@ == "status"@ && plan.status.1@ == "active"@);
    assert(plan.absent.0@ == "staging_open_reply_loss_claimed"@ && plan.absent.1@ == "$exists"@ && !plan.absent.2);
    assert(plan.update.0@ == "$set"@ && plan.update.1@ == "staging_open_reply_loss_claimed"@ && plan.update.2);
    assert(plan.timeout_seconds == 2);
}

pub fn a_failed_claim_is_not_an_unchanged_row() {
    let claimed = open_reply_claim_answer(ClaimResponse::Modified(1));
    let unchanged = open_reply_claim_answer(ClaimResponse::Modified(0));
    let failed = open_reply_claim_answer(ClaimResponse::Failed);
    let late = open_reply_claim_answer(ClaimResponse::TimedOut);
    assert(claimed is Claimed && unchanged is Unchanged && failed is Unconfirmed && late is Unconfirmed); // checks open_reply_claim_answer_rule with open_reply_loss_client::a_failed_claim_is_not_an_unchanged_row in open_reply_loss::a_failed_claim_is_not_an_unchanged_row
}

pub fn claim_ack_requires_one_confirmed_write(modified: Option<u64>) {
    let result = open_reply_claim_ack(modified);
    let confirmed = open_reply_claim_ack(Some(1));
    let empty = open_reply_claim_ack(Some(0));
    let excess = open_reply_claim_ack(Some(2));
    let unconfirmed = open_reply_claim_ack(None);
    assert((result is Claimed) <==> modified == Some(1)); // checks open_reply_claim_ack_rule with open_reply_loss_client::claim_ack_requires_one_confirmed_write in open_reply_loss::claim_accepts_only_one_confirmed_modification
    assert((result is Unconfirmed) <==> modified is None);
    assert(confirmed is Claimed && empty is Unchanged && excess is Unchanged && unconfirmed is Unconfirmed);
}

} // verus!
