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
}
