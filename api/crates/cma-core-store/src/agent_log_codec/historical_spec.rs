use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn retained_event_tag_rule(tag: Option<&str>, result: bool) -> bool {
    result == (tag matches Some(tag)
        && (tag@ == "work_step_completed"@ || tag@ == "work_step_failed"@))
}

pub open spec fn historical_preparation_step_rule(step: HistoricalStep, result: bool) -> bool {
    result == set![
        HistoricalStep::WaitForWorkspace,
        HistoricalStep::AddWorktree,
        HistoricalStep::MaterializeHome,
        HistoricalStep::InstallSkill,
        HistoricalStep::OpenConversation,
        HistoricalStep::PublishReady,
    ].contains(step)
}

}
