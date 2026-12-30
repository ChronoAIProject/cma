verus! {
    pub open spec fn checkpoint_lease_record_rule<T>(request: &str, saved: Option<(&str, T)>, result: Option<T>) -> bool {
        let same = saved.is_some() && saved.unwrap().0@ == request@;
        match result {
            Some(lease) => same && saved.unwrap().1 == lease,
            None => !same,
        }
    }

    pub open spec fn checkpoint_lease_rule(evidence: Lease, fence: u64, active: bool, result: bool) -> bool {
        result == (evidence == Lease::Retained(true)
            || (evidence == Lease::LegacyBlank && (fence, active) == (0u64, false))
            || (evidence == Lease::LegacySettled(Some(fence)) && fence > 0))
    }

    pub open spec fn checkpoint_anchor_rule(required: bool, saved: Option<u64>, requested: u64, result: bool) -> bool {
        !result <==> (required && (saved.is_none() || saved.unwrap() < requested))
    }

    pub open spec fn checkpoint_replay_rule<T>(recorded: Option<(bool, bool, T)>, result: Replay<T>) -> bool {
        match result {
            Replay::Missing => recorded.is_none() || !recorded.unwrap().0,
            Replay::Conflict => recorded.is_some() && recorded.unwrap().0 && !recorded.unwrap().1,
            Replay::Exact(outcome) => recorded == Some((true, true, outcome)),
        }
    }

    pub open spec fn checkpoint_status_rule(live: bool, capacity: bool, failed: bool, result: bool) -> bool {
        !result <==> (!live && (!capacity || !failed))
    }

    pub open spec fn checkpoint_turn_rule(closed: bool, timeout: bool, after: u64, current: u64, result: bool) -> bool {
        !result <==> ((!closed && timeout) || (closed && after != current))
    }

    pub open spec fn checkpoint_identity_value(agent: Identity) -> (Seq<char>, Seq<char>, Seq<char>, Seq<char>, u64) {
        (agent.agent@, agent.created_at@, agent.creation_identity@, agent.creation_fingerprint@, agent.next_fence)
    }

    pub open spec fn checkpoint_identity_rule(expected: ExpectedIdentity, stored: StoredIdentity, result: bool) -> bool {
        result == (checkpoint_identity_value(expected.0) == checkpoint_identity_value(stored.0))
    }

}
