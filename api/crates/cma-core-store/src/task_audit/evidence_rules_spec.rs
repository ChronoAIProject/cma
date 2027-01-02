verus! {
    pub open spec fn audit_legacy_scan_rule(
        observation: Result<(), AuditReadError>, outcome: Result<LegacyScan, &'static str>,
    ) -> bool {
        match outcome {
            Err(label) => (observation matches Err(error) && error == AuditReadError::Driver)
                && label@ == "database"@,
            Ok(LegacyScan::Complete) => observation.is_ok(),
            Ok(LegacyScan::Unavailable) => observation matches Err(error) && error == AuditReadError::Unavailable,
            Ok(LegacyScan::Invalid) => observation matches Err(error) && error == AuditReadError::Invalid,
        }
    }

    pub open spec fn audit_legacy_evidence_rule<E>(
        evidence: Option<E>, scan: LegacyScan, terminals: u64, outcome: LegacyEvidence<E>,
    ) -> bool {
        let invalid = evidence.is_none() || scan == LegacyScan::Invalid;
        let unavailable = evidence.is_some() && scan == LegacyScan::Unavailable;
        let duplicate = evidence.is_some() && scan == LegacyScan::Complete && terminals > 1;
        match outcome {
            LegacyEvidence::Classify(label) =>
                (label@ == "evidence_invalid"@ && invalid)
                || (label@ == "evidence_unavailable"@ && unavailable)
                || (label@ == "duplicate_terminal"@ && duplicate),
            LegacyEvidence::Verify(value) =>
                evidence == Some(value) && scan == LegacyScan::Complete && terminals <= 1,
        }
    }

    pub open spec fn audit_response_status_rule(status: AgentResponseStatus, result: AuditStatus) -> bool {
        match status {
            AgentResponseStatus::Queued => result == AuditStatus::Queued,
            AgentResponseStatus::InProgress => result == AuditStatus::InProgress,
            AgentResponseStatus::WaitingAction => result == AuditStatus::WaitingAction,
            AgentResponseStatus::Completed => result == AuditStatus::Completed,
            AgentResponseStatus::Failed => result == AuditStatus::Failed,
            AgentResponseStatus::Cancelled => result == AuditStatus::Cancelled,
        }
    }

    pub open spec fn audit_undispatched_rule(status: AuditStatus, failure: bool, label: &str) -> bool {
        let unfinished = status == AuditStatus::Queued || status == AuditStatus::WaitingAction;
        let receipt = status == AuditStatus::Cancelled || (status == AuditStatus::Failed && failure);
        (unfinished && label@ == "unfinished"@)
            || (receipt && label@ == "receipt_terminal"@)
            || (!unfinished && !receipt && label@ == "status_mismatch"@)
    }

    pub open spec fn audit_deferred_rule(deferred: bool, outcome: Option<&str>) -> bool {
        deferred == outcome.is_some()
            && (outcome matches Some(label) ==> label@ == "evidence_deferred"@)
    }

    pub open spec fn audit_verified_status_rule(
        durable: AuditStatus, observed: Option<AuditStatus>, label: &str,
    ) -> bool {
        let terminal = durable == AuditStatus::Completed || durable == AuditStatus::Failed || durable == AuditStatus::Cancelled;
        (observed.is_none() && label@ == "evidence_invalid"@)
            || (observed.is_some() && observed.unwrap() != durable && label@ == "status_mismatch"@)
            || (observed == Some(durable) && terminal && label@ == "verified_terminal"@)
            || (observed == Some(durable) && !terminal && label@ == "unfinished"@)
    }

    pub open spec fn audit_read_failure_rule(error: AuditReadError, result: Result<&str, &str>) -> bool {
        match result {
            Err(label) => error == AuditReadError::Driver && label@ == "database"@,
            Ok(label) =>
                (error == AuditReadError::Unavailable && label@ == "evidence_unavailable"@)
                || (error == AuditReadError::Invalid && label@ == "evidence_invalid"@),
        }
    }

    pub open spec fn audit_agent_rule<A, E>(
        observation: Option<Result<A, E>>, result: Result<A, &str>,
    ) -> bool {
        match result {
            Ok(agent) => observation == Some(Ok(agent)),
            Err(label) =>
                (observation.is_none() && label@ == "evidence_missing"@)
                || (observation.is_some() && observation.unwrap().is_err() && label@ == "evidence_invalid"@),
        }
    }

    pub open spec fn audit_terminal_count_rule(expected: u64, terminal: Option<u64>, increment: bool) -> bool {
        increment <==> terminal == Some(expected)
    }

    pub open spec fn audit_terminal_turn_rule(event: LogEvent, terminal: Option<u64>) -> bool {
        match event {
            LogEvent::TurnCompleted(turn) => terminal == Some(turn),
            LogEvent::TurnInterrupted(turn) => terminal == Some(turn),
            LogEvent::TurnFailed(turn) => terminal == Some(turn),
            _ => terminal is None,
        }
    }

    pub open spec fn audit_dispatch_turn_rule(dispatch: Option<u64>, turn: u64) -> bool {
        (dispatch.is_none() && turn == 0) || dispatch == Some(turn)
    }

    pub open spec fn audit_agent_query_rule(id: &str, query: AuditAgentQuery) -> bool {
        query.field@ == "_id"@ && query.id@ == id@ && query.max_ms == 1_000
    }

    pub open spec fn audit_evidence_source_rule<S>(
        source: Result<Option<S>, AuditReadError>, outcome: Result<AuditEvidenceSource<S>, &str>,
    ) -> bool {
        match outcome {
            Ok(AuditEvidenceSource::Certified(value)) => source == Ok(Some(value)),
            Ok(AuditEvidenceSource::Legacy) => source == Ok(None),
            Ok(AuditEvidenceSource::ClassifyAll(label)) =>
                (source == Err(AuditReadError::Unavailable) && label@ == "evidence_unavailable"@)
                || (source == Err(AuditReadError::Invalid) && label@ == "evidence_invalid"@),
            Err(label) => source == Err(AuditReadError::Driver) && label@ == "database"@,
        }
    }

    pub open spec fn audit_observed_evidence_rule<T, E>(
        evidence: Option<T>, observed: Result<(), E>, kept: Option<T>,
    ) -> bool {
        &&& (kept is Some) == (evidence is Some && observed.is_ok())
        &&& (kept is Some ==> kept == evidence)
    }

    pub open spec fn audit_evidence_failure_rule(observed: StoredAuditFailure, error: AuditReadError) -> bool {
        &&& error is Driver <==> observed is Driver
        &&& error is Unavailable <==> observed is Unavailable
    }
}
