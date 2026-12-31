verus! {

pub open spec fn version_key(value: Option<&str>) -> Option<Seq<char>> {
    match value {
        Some(value) => Some(value@),
        None => None,
    }
}

pub open spec fn skill_key(skill: Skill<'_>) -> (SkillSource, Seq<char>, Option<Seq<char>>) {
    (skill.source, skill.id@, version_key(skill.version))
}

pub open spec fn pending_skill_reference_rule(latest: Option<(Skill<'_>, AgentSkillInstallStatus)>, result: Option<Skill<'_>>) -> bool {
    if latest is Some && latest->Some_0.1 is Pending {
        result == Some(latest->Some_0.0)
    } else {
        result is None
    }
}

pub open spec fn first_skill_reference_rule(id: &str, history: &[Skill<'_>], result: Option<Skill<'_>>) -> bool {
    match result {
        Some(reference) => exists|i: int| 0 <= i < history@.len() && (#[trigger] history@[i]) == reference
            && reference.id@ == id@
            && forall|j: int| 0 <= j < i ==> (#[trigger] history@[j]).id@ != id@,
        None => forall|i: int| 0 <= i < history@.len() ==> (#[trigger] history@[i]).id@ != id@,
    }
}

pub open spec fn same_skill_rule(left: Skill<'_>, right: Skill<'_>, result: bool) -> bool {
    result == (skill_key(left) == skill_key(right))
}

pub open spec fn skill_plan_rule(request: Skill<'_>, history: SkillHistory<'_>, upgrades: bool, result: SkillPlan) -> bool {
    let pending = history.pending is Some && skill_key(history.pending->Some_0) == skill_key(request);
    let terminal = history.installed is Some && skill_key(history.installed->Some_0) == skill_key(request);
    let version_blocked = !upgrades && history.installed is Some && version_key(history.installed->Some_0.version) != version_key(request.version);
    let past = history.installed is None && history.first_attempt is Some;
    let available = !pending && !version_blocked && history.idle;
    let new = available && history.installed is None && history.first_attempt is None;
    let eligible = (new && history.profile is None && history.distinct < 32)
        || (available && history.installed is Some && !terminal);
    match result {
        SkillPlan::Current => pending || (available && (terminal || past && skill_key(history.first_attempt->Some_0) == skill_key(request))),
        SkillPlan::UpgradeDisabled => !pending && version_blocked,
        SkillPlan::Busy => !pending && !version_blocked && !history.idle,
        SkillPlan::FailedBefore => available && past && skill_key(history.first_attempt->Some_0) != skill_key(request),
        SkillPlan::MissingMaterial => new && history.profile is Some,
        SkillPlan::Capacity => new && history.profile is None && history.distinct >= 32,
        SkillPlan::HistoryFull => eligible && history.attempts >= 128,
        SkillPlan::Admit => eligible && history.attempts < 128,
    }
}

}
