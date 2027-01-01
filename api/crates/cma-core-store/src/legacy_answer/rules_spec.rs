verus! {
    pub open spec fn legacy_answer_scope_rule(
        expected: AnswerScope<'_>, current: AnswerScope<'_>, accepted: bool,
    ) -> bool {
        let same_identity = (
            expected.incarnation@, expected.owner@, expected.worktree@, expected.workspace@, expected.sandbox@,
        ) == (
            current.incarnation@, current.owner@, current.worktree@, current.workspace@, current.sandbox@,
        );
        accepted <==> same_identity && expected.head <= current.head
    }

    pub open spec fn legacy_answer_window_rule(sequence: i128, head: i128, accepted: bool) -> bool {
        accepted <==> 1 < sequence < head
    }

    pub open spec fn witness_hex(byte: u8) -> bool {
        48 <= byte <= 57 || 65 <= byte <= 70 || 97 <= byte <= 102
    }

    pub open spec fn witness_is_valid(witness: WitnessFacts<'_>) -> bool {
        witness.sequence > 0 && witness.digest@.len() == 64
            && forall|i: int| 0 <= i < witness.digest@.len() ==> witness_hex(#[trigger] witness.digest@[i])
    }

    pub open spec fn legacy_answer_witness_rule(witness: WitnessFacts<'_>, valid: bool) -> bool {
        valid <==> witness_is_valid(witness)
    }

    pub open spec fn legacy_answer_replay_rule(
        stored: WitnessFacts<'_>, observed: WitnessFacts<'_>, matched: bool,
    ) -> bool {
        let left = stored.digest@;
        let right = observed.digest@;
        let same_digest = left.len() == right.len()
            && forall|i: int| 0 <= i < left.len() ==> #[trigger] left[i] == right[i];
        matched <==> stored.sequence == observed.sequence && same_digest
    }

    pub open spec fn legacy_answer_stored_proof_rule(
        proof: ProofFacts<'_>, key: &str, owner: &str, sequence: i64, head: i64, accepted: bool,
    ) -> bool {
        let exact_binding = proof.key@ == key@ && proof.owner@ == owner@
            && proof.answer.sequence == sequence && witness_is_valid(proof.answer);
        let legal_phase = match proof.phase {
            PhaseFacts::Prefix { before } => 2 <= before <= sequence,
            PhaseFacts::Suffix { start, after } =>
                witness_is_valid(start) && start.sequence < sequence <= after <= head,
            PhaseFacts::Ready { start, end } =>
                witness_is_valid(start) && witness_is_valid(end) && start.sequence < sequence < end.sequence <= head,
        };
        accepted <==> exact_binding && legal_phase
    }

    pub open spec fn legacy_answer_page_charge_rule(bytes: usize, size: usize, charge: Option<usize>) -> bool {
        let total = bytes as int + size as int;
        match charge {
            Some(charged) => charged as int == total && (bytes == 0 || total <= 4 * 1024 * 1024),
            None => bytes > 0 && total > 4 * 1024 * 1024,
        }
    }

    pub open spec fn legacy_answer_scan_plan_rule<W>(position: ScanPosition<W>, head: i64, plan: ScanPlan<W>) -> bool {
        match plan {
            ScanPlan::Prefix { before, expected } => position == ScanPosition::Prefix(before)
                && before >= 2 && expected as int == before as int - 1,
            ScanPlan::Suffix { start, after, through, expected } => position == ScanPosition::Suffix { start, after }
                && through == head && after < through && expected as int == after as int + 1,
            ScanPlan::Refuse => match position {
                ScanPosition::Prefix(before) => before < 2,
                ScanPosition::Suffix { after, .. } => after >= head,
                ScanPosition::Ready => true,
            },
        }
    }

    pub open spec fn legacy_answer_scan_row_rule(expected: i64, head: i64, eligible: bool) -> bool {
        eligible <==> 0 < expected <= head
    }

    pub open spec fn legacy_answer_scan_advance_rule(
        expected: i64, head: i64, direction: ScanDirection, next: Option<i64>,
    ) -> bool {
        match next {
            Some(sequence) => 0 < expected <= head
                && match direction {
                    ScanDirection::Descending => sequence as int == expected as int - 1,
                    ScanDirection::Ascending => expected < head && sequence as int == expected as int + 1,
                },
            None => expected <= 0 || expected > head || (direction == ScanDirection::Ascending && expected == head),
        }
    }

    pub open spec fn legacy_answer_write_guard_rule(agent: &str, revision: i64, head: i64, guard: PreparationGuard<'_>) -> bool {
        guard.agent@ == agent@ && (guard.revision, guard.head) == (revision, head)
            && guard.schema == 1 && !guard.quarantine_exists
    }

    pub open spec fn legacy_answer_write_match_rule(matched: u64, accepted: bool) -> bool {
        accepted <==> matched == 1
    }

    pub open spec fn legacy_answer_point_query_rule(agent: &str, sequence: i64, snapshot: bool, plan: PointQuery<'_>) -> bool {
        plan.agent@ == agent@ && plan.sequence == sequence && plan.snapshot == snapshot
            && plan.agent_field@ == "agent_id"@ && plan.sequence_field@ == "seq"@
            && plan.hint@ == "agent_log_sequence"@
    }

    pub open spec fn legacy_answer_point_lineage_rule(
        requested_agent: &str, requested_seq: i64, stored_agent: &str, stored_seq: i64, accepted: bool,
    ) -> bool {
        accepted <==> (requested_agent@, requested_seq) == (stored_agent@, stored_seq)
    }

    pub open spec fn legacy_answer_point_evidence_rule(
        requested_agent: &str, requested_seq: i64, stored_agent: &str, stored_seq: i64,
        utc: Option<u64>, accepted: bool,
    ) -> bool {
        accepted <==> utc is Some && (requested_agent@, requested_seq) == (stored_agent@, stored_seq)
    }

    pub open spec fn legacy_answer_coordinate_rule(value: u64, signed: Option<i64>) -> bool {
        match signed {
            Some(coordinate) => coordinate as int == value as int,
            None => value as int > i64::MAX as int,
        }
    }

    pub open spec fn legacy_answer_ready_bound_rule(end: i64, head: i64, accepted: bool) -> bool {
        accepted <==> head >= end
    }

    pub open spec fn legacy_answer_preparation_dispatch_rule<W>(
        phase: &Phase<W>, result: (Option<(&W, &W)>, &str),
    ) -> bool {
        match phase {
            Phase::Ready { start, end } => result.1@ == "ready"@
                && result.0 == Some((start, end)),
            Phase::Prefix { .. } | Phase::Suffix { .. } =>
                result.1@ == "preparing"@ && result.0.is_none(),
        }
    }

    pub open spec fn legacy_answer_scan_query_rule(
        phase: &Phase<Witness>, head: i64, query: Option<ScanQuery<'_>>,
    ) -> bool {
        match phase {
            Phase::Prefix { before } => match query {
                Some(read) => *before >= 2 && read.verify_start.is_none()
                    && read.first_field@ == "$lt"@ && read.first_bound == *before
                    && read.second_field@ == "$gt"@ && read.second_bound == 0
                    && read.expected as int == *before as int - 1
                    && read.order == -1 && read.direction == ScanDirection::Descending,
                None => *before < 2,
            },
            Phase::Suffix { start, after } => match query {
                Some(read) => *after < head && read.verify_start == Some(start)
                    && read.first_field@ == "$gt"@ && read.first_bound == *after
                    && read.second_field@ == "$lte"@ && read.second_bound == head
                    && read.expected as int == *after as int + 1
                    && read.order == 1 && read.direction == ScanDirection::Ascending,
                None => *after >= head,
            },
            Phase::Ready { .. } => query.is_none(),
        }
    }

    pub open spec fn legacy_answer_preparation_status_rule(ready: bool, status: &str) -> bool {
        (status@ == "ready"@ <==> ready) && (status@ == "preparing"@ <==> !ready)
    }

    pub open spec fn legacy_answer_scan_action_rule(
        scan: AnswerScan, sequence: u64, event: AnswerEvent, action: ScanAction,
    ) -> bool {
        let start = scan == AnswerScan::Prefix && event == AnswerEvent::TurnStarted(sequence);
        let end = match scan {
            AnswerScan::Suffix { turn } => event == AnswerEvent::TurnCompleted(turn),
            _ => false,
        };
        let ordinary = (scan == AnswerScan::Prefix && event == AnswerEvent::Message)
            || (scan != AnswerScan::Ready && event == AnswerEvent::Other);
        (action == ScanAction::FoundStart <==> start)
            && (action == ScanAction::FoundEnd <==> end)
            && (action == ScanAction::Continue <==> ordinary)
            && (action == ScanAction::Corrupt <==> scan == AnswerScan::Ready)
    }

    pub open spec fn legacy_answer_scan_transition_rule(
        phase: Phase<Witness>, expected: i64, row: u64, event: AnswerEvent, answer: i64,
        step: PhaseStep,
    ) -> bool {
        match phase {
            Phase::Prefix { .. } => match step {
                PhaseStep::ReadStart { after } => event == AnswerEvent::TurnStarted(row) && after == answer,
                PhaseStep::Continue(Phase::Prefix { before }) =>
                    (event == AnswerEvent::Other || event == AnswerEvent::Message) && before == expected,
                PhaseStep::Refuse => event != AnswerEvent::TurnStarted(row)
                    && event != AnswerEvent::Other && event != AnswerEvent::Message,
                _ => false,
            },
            Phase::Suffix { start, .. } => match step {
                PhaseStep::ReadEnd { start: found } =>
                    event == AnswerEvent::TurnCompleted(start.seq as u64) && found == start,
                PhaseStep::Continue(Phase::Suffix { start: retained, after }) =>
                    event == AnswerEvent::Other && retained == start && after == expected,
                PhaseStep::Refuse => event != AnswerEvent::TurnCompleted(start.seq as u64) && event != AnswerEvent::Other,
                _ => false,
            },
            Phase::Ready { .. } => step is Corrupt,
        }
    }

    pub open spec fn legacy_answer_endpoints_rule(
        start: u64, first: AnswerEvent, last: AnswerEvent, valid: bool,
    ) -> bool {
        valid <==> first == AnswerEvent::TurnStarted(start) && last == AnswerEvent::TurnCompleted(start)
    }

    pub open spec fn legacy_answer_content_rule(message: Option<&str>, result: Option<&str>) -> bool {
        match (message, result) {
            (Some(original), Some(retained)) => retained == original && retained@ == original@
                && exists|i: int| 0 <= i < original@.len() && !(#[trigger] original@[i]).is_whitespace(),
            (Some(original), None) => forall|i: int| 0 <= i < original@.len() ==> (#[trigger] original@[i]).is_whitespace(),
            (None, possible) => possible.is_none(),
        }
    }

    pub open spec fn legacy_answer_current_row_rule<R>(row: Option<(R, bool)>, plan: CurrentRow<R>) -> bool {
        match plan {
            CurrentRow::Missing => row.is_none(),
            CurrentRow::Quarantined => row matches Some((_, true)),
            CurrentRow::CheckFormat(found) => row == Some((found, false)),
        }
    }

    pub open spec fn legacy_answer_current_format_rule<F, E>(
        observed: Result<Option<F>, E>, plan: CurrentFormat<E>,
    ) -> bool {
        match plan {
            CurrentFormat::Decode => observed == Ok(None),
            CurrentFormat::Advanced => observed matches Ok(Some(_)),
            CurrentFormat::Invalid(error) => observed == Err(error),
        }
    }

    pub open spec fn legacy_answer_receipt_points_rule(
        start: i64, answer: i64, terminal: i64, points: [i64; 3],
    ) -> bool {
        let coordinates = points@;
        coordinates[0] == start && coordinates[1] == answer && coordinates[2] == terminal
    }

    pub open spec fn legacy_answer_account_gate_rule<E>(observed: Result<bool, E>, gate: AccountReadiness<E>) -> bool {
        match gate {
            AccountReadiness::Proceed => observed == Ok(false),
            AccountReadiness::Erasing => observed == Ok(true),
            AccountReadiness::Unavailable(error) => observed == Err(error),
        }
    }

    pub open spec fn legacy_answer_key_parts_rule(
        incarnation: &str, sequence: i64, parts: (&str, i64),
    ) -> bool {
        parts.0@ == incarnation@ && parts.1 == sequence
    }
}
