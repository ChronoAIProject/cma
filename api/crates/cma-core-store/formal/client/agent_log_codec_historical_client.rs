use cma_core_store::agent_log_codec::historical::{
    historical_preparation_step, retained_event_tag, HistoricalStep,
};
use vstd::prelude::*;

verus! {

fn retained_decoder_accepts_only_the_two_work_step_tags() {
    proof {
        reveal_strlit("work_step_completed");
        reveal_strlit("work_step_failed");
        reveal_strlit("deleted");
    }
    let completed = retained_event_tag(Some("work_step_completed"));
    let failed = retained_event_tag(Some("work_step_failed"));
    let current = retained_event_tag(Some("deleted"));
    let absent = retained_event_tag(None);
    assert(completed && failed && !current && !absent); // checks retained_event_tag_rule with retained_decoder_accepts_only_the_two_work_step_tags in agent_log_codec_historical::retained_work_step_tags_keep_the_old_decode_order
}

fn preparation_failure_keeps_the_six_initial_actions() {
    let workspace = historical_preparation_step(HistoricalStep::WaitForWorkspace);
    let worktree = historical_preparation_step(HistoricalStep::AddWorktree);
    let home = historical_preparation_step(HistoricalStep::MaterializeHome);
    let skill = historical_preparation_step(HistoricalStep::InstallSkill);
    let conversation = historical_preparation_step(HistoricalStep::OpenConversation);
    let ready = historical_preparation_step(HistoricalStep::PublishReady);
    let teardown = historical_preparation_step(HistoricalStep::RemoveHome);
    let connection = historical_preparation_step(HistoricalStep::PublishConnection);
    assert(workspace && worktree && home && skill && conversation && ready && !teardown && !connection); // checks historical_preparation_step_rule with preparation_failure_keeps_the_six_initial_actions in agent_log_codec_historical::retained_failure_keeps_its_exact_stage_and_original_payload
}

}
