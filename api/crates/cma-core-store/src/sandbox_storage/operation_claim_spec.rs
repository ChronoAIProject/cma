verus! {
    pub open spec fn operation_claim_admission_rule(
        policy: ClaimPolicy, current_member: &str, current_epoch: u64, member: &str, epoch: u64,
        result: ClaimAdmission,
    ) -> bool {
        let same = member@ == current_member@;
        let routable = (policy is Expired)
            || (policy is TerminatedOwner && !same)
            || (policy is Unclaimed && current_member@ == "unclaimed"@ && member@ != "unclaimed"@);
        let valid_epoch = if same { epoch == current_epoch } else { epoch > current_epoch };
        &&& (result is Superseded) <==> !routable
        &&& (result is Proceed) <==> routable && member@.len() > 0 && valid_epoch
        &&& (result is InvalidCustody) <==> routable && (member@.len() == 0 || !valid_epoch)
    }

    pub open spec fn operation_claim_read_rule(
        policy: ClaimPolicy, current_member: &str, phase: OpExecPhase, observed_expiry: i64, now: i64,
        result: &ClaimRead<'_>,
    ) -> bool {
        &&& result.phase == phase && !result.require_live_lease
        &&& result.retry_due_at == now
        &&& result.terminated_member == (if policy is TerminatedOwner { Some(current_member) } else { None })
        &&& (policy is Expired ==> result.lease == ClaimLeaseRead::Expired {
            observed: observed_expiry, at_most: now,
        })
        &&& (!(policy is Expired) ==> result.lease == ClaimLeaseRead::Exact(observed_expiry))
    }

    pub open spec fn operation_claim_successor_rule(
        current_member: &str, current_epoch: u64, member: &str, epoch: u64,
        result: &ClaimSuccessor<'_>,
    ) -> bool {
        let incumbent = member@ == current_member@;
        &&& (incumbent ==> result.replacement is None)
        &&& (!incumbent ==> result.replacement == Some(member))
        &&& (current_epoch == 0 ==> result.epoch == ClaimEpoch::Exact(0))
        &&& (current_epoch != 0 && incumbent ==> result.epoch == ClaimEpoch::Exact(epoch))
        &&& (current_epoch != 0 && !incumbent ==> result.epoch == ClaimEpoch::AfterReservations(epoch))
    }

    pub open spec fn lost_create_issuance_admission_rule(
        lease: &ActiveOpLease,
        lost: LostIssuance,
        allowed: bool,
    ) -> bool {
        let custody = cma_sandbox_domain::lease::lease_facts(lease);
        let origin = match custody.3 { Some(fence) => fence, None => custody.2 };
        allowed == (
            custody.7 is Executing
            && ((custody.1 is ClaimPreparedSandbox && (lost is Settled || origin < custody.2))
                || (custody.1 is ProvisionSandbox && lost is Settled))
        )
    }

    pub open spec fn advance_operation_claim_rule(
        previous: &ActiveOpLease,
        plan: &ClaimSuccessor<'_>,
        now: i64,
        result: &Option<AdvancedClaim>,
    ) -> bool {
        let replacement = match plan.replacement { Some(member) => Some(member@), None => None };
        let successor = match result { Some(advanced) => Some(advanced.lease), None => None };
        &&& cma_sandbox_domain::lease::lease_custody_rule(previous, replacement, now, successor)
        &&& (result matches Some(advanced) ==> advanced.epoch == plan.epoch)
    }

    pub open spec fn incumbent_renewal_plan_rule(
        incumbent: &ActiveOpLease, now: i64, result: IncumbentRenewal,
    ) -> bool {
        let lease = cma_sandbox_domain::lease::lease_facts(incumbent);
        let candidate = now as int + 5_000;
        let live = now < lease.5 && lease.5 as int <= candidate <= i64::MAX as int;
        let cap = if lease.7 is Executing && (lease.6 as int) < candidate {
            lease.6 as int
        } else {
            candidate
        };
        &&& (result is Mismatch) <==> !live
        &&& (result is AtDeadline) <==> live && cap <= lease.5 as int
        &&& (result is Extend) <==> live && cap > lease.5 as int
        &&& result matches IncumbentRenewal::Extend(expiry) ==> expiry as int == cap
    }

    pub open spec fn incumbent_renewal_readback_rule(
        incumbent: ReceiverClaim<'_>, observed: ReceiverClaim<'_>, written_until: i64, confirmed: bool,
    ) -> bool {
        confirmed <==> cma_operation_runner::receiver::revive_operation_renewal_result(observed, incumbent, true)
            && cma_sandbox_domain::lease::lease_facts(observed.lease).5 >= written_until
    }

    pub open spec fn displaced_lease_release_rule(
        resource: ReceiverResource<'_>, lease: &ActiveOpLease, phases: Option<&[&str]>,
    ) -> bool {
        let held = cma_sandbox_domain::lease::lease_facts(lease);
        let accepted = resource is Sandbox && held.4.len() > 0;
        &&& (accepted ==> phases is Some)
        &&& (phases is Some ==> accepted)
        &&& phases matches Some(list) ==> {
            if held.7 is Executing {
                &&& list@.len() == 2
                &&& list@[0]@ == "executing"@
                &&& list@[1]@ == "fencing_rollback"@
            } else {
                &&& list@.len() == 1
                &&& list@[0]@ == "fencing_rollback"@
            }
        }
    }

    pub open spec fn claim_termination_member_rule(member: &str, allowed: bool) -> bool {
        allowed <==> member@.len() > 0
    }

    pub open spec fn claim_termination_batch_rule<T>(batch: &[T], allowed: bool) -> bool {
        allowed <==> batch@.len() > 0
    }

    pub open spec fn claim_write_epoch_rule(epoch: u64, result: Result<Option<i64>, ()>) -> bool {
        &&& (result is Err) <==> epoch > i64::MAX as u64
        &&& (result == Ok(None)) <==> epoch == 0
        &&& result matches Ok(Some(value)) ==> value as int == epoch as int
    }

    pub open spec fn claim_write_fence_rule(
        successor: &ActiveOpLease, acknowledged: u64, confirmed: bool,
    ) -> bool {
        confirmed <==> acknowledged == cma_sandbox_domain::lease::lease_facts(successor).2
    }

    pub open spec fn claim_commit_action_rule<S, E>(
        commit: CommitResolution<E>, successor: S, action: ClaimCommitAction<S, E>,
    ) -> bool {
        match action {
            ClaimCommitAction::Committed(returned) =>
                commit is Committed && returned == successor,
            ClaimCommitAction::ReadBack { successor: retained, error } =>
                commit == CommitResolution::Unknown(error) && retained == successor,
            ClaimCommitAction::Retry(error) => commit == CommitResolution::Retry(error),
            ClaimCommitAction::Failed(error) => commit == CommitResolution::Failed(error),
        }
    }

    pub open spec fn claim_commit_readback_rule<S, R, E>(
        successor: S, observed: Result<R, E>, result: Result<Confirmed<S>, E>,
    ) -> bool {
        match result {
            Ok(Confirmed::Replayed(value)) => observed is Ok && value == successor,
            Err(error) => observed == Err(error),
            _ => false,
        }
    }
}
