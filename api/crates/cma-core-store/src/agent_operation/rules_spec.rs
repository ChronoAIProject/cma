verus! {
    pub open spec fn exact_revive_admission(
        parent_is_revive: bool,
        parent_is_executing: bool,
        allocated_fence: u64,
        live: Option<LiveRevive<'_>>,
        operation: &str,
        abandoned: Option<&str>,
        result: Option<ReviveAdmission>,
    ) -> bool {
        let current = match live {
            Some(lease) => lease.is_revive && lease.is_executing && lease.fence == allocated_fence,
            None => true,
        };
        let exact_replay = match live {
            Some(lease) => lease.operation@ == operation@,
            None => false,
        };
        let permits_replacement = match live {
            Some(lease) => match abandoned {
                Some(abandoned) => abandoned@ == lease.operation@,
                None => false,
            },
            None => true,
        };
        let holds_revive = parent_is_revive && parent_is_executing && current;
        &&& (result == Some(ReviveAdmission::Reuse)) == (holds_revive && exact_replay)
        &&& (result == Some(ReviveAdmission::Install((allocated_fence as int + 1) as u64)))
            == (holds_revive && !exact_replay && permits_replacement && allocated_fence < i64::MAX as u64)
        &&& result.is_none() == (!holds_revive
            || (!exact_replay && (!permits_replacement || allocated_fence >= i64::MAX as u64)))
    }

    pub open spec fn exact_admission_time(deadline: i64, duration: i64, result: Option<i64>) -> bool {
        let admitted = deadline as int - duration as int;
        result == if i64::MIN <= admitted <= i64::MAX { Some(admitted as i64) } else { None }
    }

    pub open spec fn exact_positive_fence(value: Option<i64>, result: Option<u64>) -> bool {
        result == match value {
            Some(value) if value > 0 => Some(value as u64),
            _ => None,
        }
    }

    pub open spec fn operation_payload_required(fields: usize, result: bool) -> bool {
        !result == (fields == 1)
    }

    pub open spec fn attach_unsettled_operation(
        settled_id: Option<&str>, settled_fence: Option<u64>, lease_id: &str, fence: u64, result: bool,
    ) -> bool {
        let settlement_names_lease = match settled_id {
            Some(id) => id@ == lease_id@,
            None => false,
        };
        !result == (settlement_names_lease && settled_fence == Some(fence))
    }

    pub open spec fn exact_pending_agent_work(work: AgentWork, skill_with_origin: bool, result: bool) -> bool {
        result == match work {
            AgentWork::Transitioning => true,
            AgentWork::Ready => skill_with_origin,
            AgentWork::Other => false,
        }
    }
}
