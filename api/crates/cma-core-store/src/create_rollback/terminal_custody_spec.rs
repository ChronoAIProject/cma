verus! {
    use cma_sandbox_domain::lease::lease_facts;

    pub open spec fn settled_create_read_rule(
        status: SandboxStatus, stored: Option<&ActiveOpLease>, expected: &ActiveOpLease,
        receipt_fence: Option<i64>, result: SettledCreateRead,
    ) -> bool {
        match stored {
            None => result is Superseded,
            Some(stored) => {
                let old = lease_facts(stored);
                let requested = lease_facts(expected);
                let same_fence = old.2 == requested.2;
                let phase_corrupt = status is Failed
                    && old.0 == requested.0
                    && old.1 == requested.1
                    && (receipt_fence matches Some(fence) && fence as int == old.2 as int)
                    && !(old.7 is FencingRollback);
                &&& !(result is Superseded)
                &&& ((result is StaleFence) <==> !same_fence)
                &&& ((result is ContinueProvisioning) <==> (same_fence && (status is Provisioning)))
                &&& ((result is WrongPhase) <==> (same_fence && phase_corrupt))
                &&& ((result is CheckCleanup) <==> (same_fence && !(status is Provisioning) && !phase_corrupt))
            },
        }
    }

    pub open spec fn create_terminal_custody_rule(
        status: SandboxStatus, stored: &ActiveOpLease, expected: &ActiveOpLease,
        receipt_fence: Option<i64>, result: bool,
    ) -> bool {
        let actual = lease_facts(stored);
        let requested = lease_facts(expected);
        result <==> (
            status is Failed
            && (actual.0, actual.1, actual.2, actual.4) == (requested.0, requested.1, requested.2, requested.4)
            && actual.7 is FencingRollback
            && (receipt_fence matches Some(fence) && fence as int == requested.2 as int)
        )
    }

    pub open spec fn create_status_projection_rule<'a>(
        top_level: Option<&'a str>, record: Option<&str>,
        result: Result<&'a str, CreateStatusError>,
    ) -> bool {
        match (top_level, record) {
            (None, _) => result == Err(CreateStatusError::InvalidStatus),
            (Some(_), None) => result == Err(CreateStatusError::InvalidRecord),
            (Some(top), Some(inner)) => match result {
                Ok(tag) => tag == top && top@ == inner@,
                Err(error) => error is Disagrees && top@ != inner@,
            },
        }
    }

    pub open spec fn create_cleanup_read_rule<'a, T>(
        kind: MajorOpKind, has_detached_authority: bool, cleanup: Option<&'a T>,
        result: CreateCleanupRead<'a, T>,
    ) -> bool {
        let prepared = kind is ClaimPreparedSandbox
            || ((kind is ProvisionSandbox) && has_detached_authority);
        match result {
            CreateCleanupRead::Absent => cleanup is None && !prepared,
            CreateCleanupRead::Required => cleanup is None && prepared,
            CreateCleanupRead::Prepared { cleanup: value, field } =>
                prepared && cleanup == Some(value) && field@ == "op_prepared_claim_cleanup"@,
            CreateCleanupRead::Journal { cleanup: value, posts, claim, field, path } =>
                !prepared && cleanup == Some(value)
                && posts@ == "op_create_provider_posts"@ && claim@ == "claim"@
                && field@ == "claim_cleanup"@ && path@ == "op_create_provider_posts.claim.claim_cleanup"@,
        }
    }

    pub open spec fn create_terminal_predicate_rule(plan: &TerminalPredicatePlan) -> bool {
        &&& plan.expression@ == "$expr"@
        &&& plan.conjunction@ == "$and"@
        &&& plan.equality@ == "$eq"@
        &&& plan.terms@[0].0@ == "$status"@ && plan.terms@[0].1@ == "failed"@
        &&& plan.terms@[1].0@ == "$record.status"@ && plan.terms@[1].1@ == "failed"@
        &&& plan.terms@[2].0@ == "$op_lease.phase"@ && plan.terms@[2].1@ == "fencing_rollback"@
    }

    pub open spec fn settled_parent_rule<R>(row: Option<R>, result: Result<R, SettledCreateRead>) -> bool {
        match result {
            Ok(found) => row == Some(found),
            Err(read) => row is None && read is Superseded,
        }
    }

    #[verifier::prophetic]
    pub open spec fn recorded_cleanup_rule<R, E, F: FnOnce(R) -> Result<bool, E>>(
        recorded: Option<R>, same: F, result: Result<Option<R>, E>,
    ) -> bool {
        match recorded {
            None => result == Ok::<Option<R>, E>(None),
            Some(found) => match result {
                Err(error) => same.ensures((found,), Err(error)),
                Ok(Some(kept)) => kept == found && same.ensures((found,), Ok(true)),
                Ok(None) => same.ensures((found,), Ok(false)),
            },
        }
    }

    #[verifier::prophetic]
    pub open spec fn settled_confirmation_rule<L, E, F: FnOnce(L) -> Result<bool, E>, G: FnOnce() -> Result<(), E>>(
        lease: Option<L>, custody: F, cleanup: G, result: SettledConfirmation<E>,
    ) -> bool {
        match lease {
            None => result is WrongCustody,
            Some(lease) => exists|held: Result<bool, E>| #[trigger] custody.ensures((lease,), held) && match held {
                Err(error) => result == SettledConfirmation::Failed(error),
                Ok(false) => result is WrongCustody,
                Ok(true) => exists|cleaned: Result<(), E>| #[trigger] cleanup.ensures((), cleaned) && match cleaned {
                    Err(error) => result == SettledConfirmation::Failed(error),
                    Ok(_) => result is Confirmed,
                },
            },
        }
    }

    #[verifier::prophetic]
    pub open spec fn settled_replay_rule<R, E, F: FnOnce(R) -> Result<(), E>>(
        matched: Option<R>, confirm: F, result: Result<bool, E>,
    ) -> bool {
        match matched {
            None => result == Ok::<bool, E>(false),
            Some(row) => exists|checked: Result<(), E>| #[trigger] confirm.ensures((row,), checked) && match checked {
                Ok(_) => result == Ok::<bool, E>(true),
                Err(error) => result == Err::<bool, E>(error),
            },
        }
    }

    #[verifier::prophetic]
    pub open spec fn recorded_cleanup_one_answer<R, E, F: FnOnce(R) -> Result<bool, E>>(
        recorded: Option<R>, same: F,
    ) -> bool {
        match recorded {
            Some(found) => {
                &&& same.requires((found,))
                &&& exists |answer: Result<bool, E>| #[trigger] same.ensures((found,), answer)
                &&& forall |one: Result<bool, E>, other: Result<bool, E>|
                    #[trigger] same.ensures((found,), one) && #[trigger] same.ensures((found,), other)
                        ==> one == other
            },
            _ => true,
        }
    }

    #[verifier::prophetic]
    pub open spec fn settled_confirmation_one_answer<L, E, F: FnOnce(L) -> Result<bool, E>, G: FnOnce() -> Result<(), E>>(
        lease: Option<L>, custody: F, cleanup: G,
    ) -> bool {
        match lease {
            Some(held) => {
                &&& custody.requires((held,))
                &&& exists |answer: Result<bool, E>| #[trigger] custody.ensures((held,), answer)
                &&& forall |one: Result<bool, E>, other: Result<bool, E>|
                    #[trigger] custody.ensures((held,), one) && #[trigger] custody.ensures((held,), other)
                        ==> one == other
                &&& (custody.ensures((held,), Ok::<bool, E>(true)) ==> {
                    &&& cleanup.requires(())
                    &&& exists |answer: Result<(), E>| #[trigger] cleanup.ensures((), answer)
                    &&& forall |one: Result<(), E>, other: Result<(), E>|
                        #[trigger] cleanup.ensures((), one) && #[trigger] cleanup.ensures((), other)
                            ==> one == other
                })
            },
            _ => true,
        }
    }

    #[verifier::prophetic]
    pub open spec fn settled_replay_one_answer<R, E, F: FnOnce(R) -> Result<(), E>>(
        matched: Option<R>, confirm: F,
    ) -> bool {
        match matched {
            Some(row) => {
                &&& confirm.requires((row,))
                &&& exists |answer: Result<(), E>| #[trigger] confirm.ensures((row,), answer)
                &&& forall |one: Result<(), E>, other: Result<(), E>|
                    #[trigger] confirm.ensures((row,), one) && #[trigger] confirm.ensures((row,), other)
                        ==> one == other
            },
            _ => true,
        }
    }
}
