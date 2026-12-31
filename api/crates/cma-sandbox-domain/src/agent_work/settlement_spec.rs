use crate::store::runtime_activity::order::strict_byte_order;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn last_pending_skill_rule<Skill>(
    last: Option<(&Skill, AgentSkillInstallStatus)>, result: Option<&Skill>,
) -> bool {
    result == match last {
        Some((skill, AgentSkillInstallStatus::Pending)) => Some(skill),
        _ => None,
    }
}

pub open spec fn ordinary_settled_rule<Operation, Debt, Skill>(
    operation: Option<&Operation>, cleanup: &[Debt], cleanup_at: Option<&str>,
    pending: Option<&Skill>, result: bool,
) -> bool {
    result <==> operation is None && cleanup@.len() == 0 && cleanup_at is None && pending is None
}

pub open spec fn pending_skill_due_rule<Operation, Origin>(
    operation: Option<&Operation>, ready: &str, now: &str, origin: Option<&Origin>,
    expiry: Option<&str>, result: bool,
) -> bool {
    result <==> operation is None && origin is Some
        && !strict_byte_order(now.spec_bytes(), ready.spec_bytes())
        && (expiry is None || !strict_byte_order(now.spec_bytes(), expiry->Some_0.spec_bytes()))
}

}
