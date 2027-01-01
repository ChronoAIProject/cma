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

    pub open spec fn prefetch_scope_rule(
        agents: usize, commands: usize, segmented: bool, active_proofs: bool, scope: PrefetchScope,
    ) -> bool {
        &&& scope.log_tails == (agents < 64)
        &&& scope.commands == (agents < 64 && commands < 128)
        &&& scope.segmented == (agents < 64 && segmented)
        &&& scope.active_proofs == (agents < 64 && segmented && active_proofs)
    }

    pub open spec fn single_prefetch_row_rule<R>(
        first: Option<R>, second: bool, result: Result<Option<R>, SecondSandbox>,
    ) -> bool {
        match result {
            Ok(row) => !second && row == first,
            Err(_) => second && first is Some,
        }
    }

    pub open spec fn requested_lookups_rule<C>(
        claim: Option<C>, segmented: bool, active_proofs: bool, requested: RequestedLookups<C>,
    ) -> bool {
        &&& requested.claim_and_account == claim
        &&& requested.segmented == segmented
        &&& requested.active_proofs == (segmented && active_proofs)
    }

    pub open spec fn claim_evidence_rule<R, D>(
        read: Option<(Option<R>, Vec<D>)>, evidence: ClaimEvidence<R>,
    ) -> bool {
        match read {
            Some((claim, deletions)) => evidence.operation_claim == claim
                && evidence.account_erasing == (deletions@.len() > 0),
            None => evidence.operation_claim is None && !evidence.account_erasing,
        }
    }

    pub open spec fn migrated_debt_matches_rule(
        debt: MigratedDebt<'_>, keys: [&str; 3], fence: i64, matches: bool,
    ) -> bool {
        matches == (debt.fence == Some(fence) && !debt.names_operation
            && !(debt.names_resource_id || debt.names_resource_kind)
            && debt.id is Some && (debt.id->0@ == keys@[0]@ || debt.id->0@ == keys@[1]@
                || debt.id->0@ == keys@[2]@))
    }

    pub open spec fn migrated_debt_held_rule(
        debts: Seq<MigratedDebt<'_>>, keys: [&str; 3], fence: i64, held: bool,
    ) -> bool {
        held <==> exists |i: int| 0 <= i < debts.len()
            && migrated_debt_matches_rule(#[trigger] debts[i], keys, fence, true)
    }

    pub open spec fn prefetched_audit_applies_rule(
        stored: Option<&str>, incarnation: &str, applies: bool,
    ) -> bool {
        applies == (stored is Some && stored->0@ == incarnation@)
    }

    pub open spec fn prefetched_audit_position_rule(
        stored: Seq<Option<&str>>, incarnation: &str, position: Option<usize>,
    ) -> bool {
        match position {
            Some(position) => position < stored.len()
                && prefetched_audit_applies_rule(stored[position as int], incarnation, true)
                && forall |i: int| 0 <= i < position ==> prefetched_audit_applies_rule(#[trigger] stored[i], incarnation, false),
            None => forall |i: int| 0 <= i < stored.len() ==> prefetched_audit_applies_rule(#[trigger] stored[i], incarnation, false),
        }
    }
}

verus! {
    pub open spec fn usable_part_rule<T>(part: BatchPart<T>, used: Option<T>) -> bool {
        match part {
            BatchPart::Expected(value) => used == Some(value),
            _ => used is None,
        }
    }

    pub open spec fn first_row_rule<R>(rows: Seq<R>, first: Option<R>) -> bool {
        if rows.len() == 0 {
            first is None
        } else {
            first == Some(rows[0])
        }
    }
}
