verus! {
    pub open spec fn prefetch_batch_field_rule(name: &str, field: BatchField) -> bool {
        (field == BatchField::Agents) == (name@ == "agents"@)
    }

    pub open spec fn prefetch_agent_field_rule(name: &str, field: AgentField) -> bool {
        (field == AgentField::LogTails) == (name@ == "legacy_log_tail"@)
    }

    pub open spec fn prefetch_agent_evidence_rule<I, T>(
        id: Option<I>,
        tails: Option<T>,
        result: Result<(I, T), MissingEvidence>,
    ) -> bool {
        match result {
            Ok(found) => id == Some(found.0) && tails == Some(found.1),
            Err(missing) => (missing == MissingEvidence::AgentId && id is None)
                || (missing == MissingEvidence::LogTails && id is Some && tails is None),
        }
    }

    pub open spec fn prefetch_batch_evidence_rule<A>(
        agents: Option<A>,
        result: Result<A, MissingEvidence>,
    ) -> bool {
        match result {
            Ok(found) => agents == Some(found),
            Err(missing) => agents is None && missing == MissingEvidence::Agents,
        }
    }

    pub open spec fn prefetch_scope_rule(
        agents: usize, commands: usize, segmented: bool, active_proofs: bool, scope: PrefetchScope,
    ) -> bool {
        &&& scope.log_tails == (agents < 64)
        &&& scope.commands == (agents < 64 && commands < 128)
        &&& scope.segmented == (agents < 64 && segmented)
        &&& scope.active_proofs == (agents < 64 && segmented && active_proofs)
    }

    pub open spec fn migrated_debt_matches_rule(
        debt: MigratedDebt<'_>, keys: [&str; 3], fence: i64, matches: bool,
    ) -> bool {
        matches == (debt.fence == Some(fence) && !debt.names_operation && !debt.names_resource
            && debt.id is Some && (debt.id->0@ == keys@[0]@ || debt.id->0@ == keys@[1]@
                || debt.id->0@ == keys@[2]@))
    }

    pub open spec fn prefetched_audit_applies_rule(
        stored: Option<&str>, incarnation: &str, applies: bool,
    ) -> bool {
        applies == (stored is Some && stored->0@ == incarnation@)
    }
}
