verus! {
    pub open spec fn prefetch_batch_field_rule(name: &str, field: BatchField) -> bool {
        (field == BatchField::Agents) == (name@ == "agents"@)
    }

    pub open spec fn prefetch_agent_field_rule(name: &str, field: AgentField) -> bool {
        (field == AgentField::LogTails) == (name@ == "legacy_log_tail"@)
    }

    pub open spec fn missing_evidence_text_rule(missing: MissingEvidence, text: &str) -> bool {
        text@ == (match missing {
            MissingEvidence::AgentId => "missing retirement prefetch agent _id"@,
            MissingEvidence::LogTails => "missing retirement prefetch legacy_log_tail"@,
            MissingEvidence::Agents => "missing retirement prefetch agents"@,
        })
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

    pub open spec fn migrated_debt_matches_rule(
        row: MigratedDebtRow<'_>, keys: [&str; 3], fence: i64, matches: bool,
    ) -> bool {
        let fence_matches = (row.fence matches MigratedDebtFence::Int32(value) && value as int == fence as int)
            || (row.fence matches MigratedDebtFence::Int64(value) && value == fence);
        let key_matches = row.key matches Some(key)
            && (key@ == keys@[0]@ || key@ == keys@[1]@ || key@ == keys@[2]@);
        let legacy = !row.op_id_present && !row.resource_id_present && !row.resource_kind_present;
        matches == (fence_matches && legacy && key_matches)
    }
}
