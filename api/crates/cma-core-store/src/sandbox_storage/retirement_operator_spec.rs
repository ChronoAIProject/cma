verus! {
    pub open spec fn operator_retirement_read_rule<T, E>(
        observed: Result<Option<T>, E>, read: OperatorRetirementRead<T, E>,
    ) -> bool {
        match read {
            OperatorRetirementRead::Missing => observed == Ok(None),
            OperatorRetirementRead::Found(row) => observed == Ok(Some(row)),
            OperatorRetirementRead::Failed(error) => observed == Err(error),
        }
    }

    pub open spec fn operator_seal_route_rule<L>(
        current: Option<(L, LeaseObservation<'_>)>, operation: &str,
        write_fence: u64, has_seal: bool, route: OperatorSealRoute<L>,
    ) -> bool {
        let admitted = current matches Some((_, observed))
            && observed.kind is RetireSandbox && observed.id@ == operation@
            && observed.fence == write_fence;
        match route {
            OperatorSealRoute::Conflict => !admitted,
            OperatorSealRoute::ReadSeal(lease) => admitted && has_seal
                && (current matches Some((actual, _)) && lease == actual),
            OperatorSealRoute::Recover(lease) => admitted && !has_seal
                && (current matches Some((actual, _)) && lease == actual),
        }
    }

    pub open spec fn operator_unsealed_admission_rule(evidence: OperatorAdmissionEvidence<'_>, valid: bool) -> bool {
        let exact = evidence.status is Retiring
            && evidence.predecessor_revision as int + 1 == evidence.current_revision as int
            && evidence.original_operation@ == evidence.admission_operation@
            && evidence.admission_operation@ == evidence.lease_operation@
            && evidence.admission_fence == evidence.lease_fence
            && !evidence.has_expected_debts && !evidence.has_no_effect_proofs;
        valid == exact
    }

    pub open spec fn operator_admitted_at_rule(deadline: i64, budget: i64, at: Option<i64>) -> bool {
        let difference = deadline as int - budget as int;
        &&& ((at is None) <==> (difference < i64::MIN as int || difference > i64::MAX as int))
        &&& (at matches Some(accepted) ==> accepted as int == difference)
    }

    pub open spec fn operator_rebuilt_lease_matches_rule(rebuilt: OperatorRebuiltLease, matches: bool) -> bool {
        matches == (rebuilt matches OperatorRebuiltLease::Seal { exact } && exact)
    }

    pub open spec fn operator_admission_event_matches_rule(
        sandbox: &str, original: &str, change: Option<(SandboxStatus, SandboxStatus)>,
        predecessor: SandboxStatus, matches: bool,
    ) -> bool {
        let transition = change matches Some((from, to)) && from as u8 == predecessor as u8 && to is Retiring;
        matches == (sandbox@ == original@ && transition)
    }
}
