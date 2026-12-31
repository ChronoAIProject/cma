verus! {
    pub open spec fn compact_home_receipt_rule(compact: &str, attachment: &str, matches: bool) -> bool {
        matches <==> compact@ == attachment@
    }

    pub open spec fn startup_identity_rule(
        lifecycle: Option<&str>, owner: &str, key: &str, identity: StartupIdentity<'_>,
    ) -> bool {
        match identity {
            StartupIdentity::Recorded(id) => lifecycle == Some(id),
            StartupIdentity::Ingress { owner: subject, route, key: creation } =>
                lifecycle is None && (subject@, route@, creation@) == (owner@, "start_agent"@, key@),
        }
    }

    pub open spec fn prepared_agent_lease_rule(expected: &str, observed: &LeaseObservation<'_>, matches: bool) -> bool {
        matches <==> (observed.id@, observed.fence, observed.origin) == (expected@, 1, 1)
            && observed.kind is StartAgent && observed.phase is Executing
    }

    pub open spec fn startup_lineage_rule(
        parent: (&str, &str, Option<&str>), agent: (&str, &str, Option<&str>),
        status: AgentStatus, matches: bool,
    ) -> bool {
        matches <==> status is Starting && (parent.0@, parent.1@) == (agent.0@, agent.1@)
            && (parent.2 matches Some(operation) && agent.2 matches Some(child) && operation@ == child@)
    }

    pub open spec fn startup_receipt_rule(
        agent: &str, receipt_agent: Option<&str>, has_hold: bool, matches: bool,
    ) -> bool {
        matches <==> (match receipt_agent {
            Some(id) => id@ == agent@,
            None => !has_hold,
        })
    }

    pub open spec fn startup_failure_route_rule(
        parent_kind: Option<MajorOpKind>, child_holder: &str, route: StartupFailureRoute,
    ) -> bool {
        let cold = parent_kind == Some(MajorOpKind::ProvisionSandbox);
        (route is Original <==> !cold)
            && ((route matches StartupFailureRoute::RequireNoRuntimeEffects { class }
                && class@ == "agent_parent_failed"@) <==> cold && child_holder@ == "unclaimed"@)
            && (route is Conflict <==> cold && child_holder@ != "unclaimed"@)
    }

    pub open spec fn startup_write_authority_rule(
        operation_id: &str, fence: u64, settled_revision: u64, current_revision: u64,
        authority: Option<StartupWriteAuthority<'_>>,
    ) -> bool {
        match authority {
            Some(authority) => authority.operation_id@ == operation_id@
                && authority.fence as int == fence as int
                && authority.settled_revision as int == settled_revision as int
                && authority.current_revision as int == current_revision as int,
            None => fence > i64::MAX as u64
                || settled_revision > i64::MAX as u64 || current_revision > i64::MAX as u64,
        }
    }

    pub open spec fn startup_publication_rule<W, E, C>(
        write: W, event: E, command: Option<C>, steps: [Option<StartupPublication<W, E, C>>; 3],
    ) -> bool {
        steps@[0] == Some(StartupPublication::WriteAgent(write))
            && steps@[1] == Some(StartupPublication::AppendParentEvent(event))
            && (match steps@[2] {
                Some(StartupPublication::SettleCommand(receipt)) => command == Some(receipt),
                None => command is None,
                _ => false,
            })
    }

    pub open spec fn detached_home_route_rule<D, A>(
        kind: MajorOpKind, has_observed: bool, detached: Option<(D, Option<A>)>,
        result: Result<Option<(D, A)>, ()>,
    ) -> bool {
        match detached {
            None => result == Ok(None),
            Some((home, Some(authority))) => {
                let allowed = kind == MajorOpKind::ProvisionSandbox && !has_observed;
                (allowed ==> result == Ok(Some((home, authority))))
                    && (!allowed ==> result == Err(()))
            }
            Some((_, None)) => result == Err(()),
        }
    }

    pub open spec fn ordinary_home_route_rule<H, R>(
        current: Option<RollbackHomeCandidate<H>>, observed: Option<Option<R>>,
        result: OrdinaryHomeRoute<H, R>,
    ) -> bool {
        let pending = current matches Some(home)
            && !home.released && !home.has_receipt && !home.has_native_pool;
        match result {
            OrdinaryHomeRoute::Bind(home, receipt) => pending
                && (current matches Some(candidate) && candidate.home == home)
                && observed == Some(Some(receipt)),
            OrdinaryHomeRoute::Release(home) => pending && observed is None
                && (current matches Some(candidate) && candidate.home == home),
            OrdinaryHomeRoute::Keep => (pending && observed == Some(None))
                || (!pending && observed is None),
            OrdinaryHomeRoute::Conflict => !pending && observed is Some,
        }
    }

    pub open spec fn detached_stored_home_rule<H>(
        current: Option<RollbackHomeCandidate<H>>, action: DetachedStoredHome<H>,
    ) -> bool {
        match action {
            DetachedStoredHome::Install => current is None,
            DetachedStoredHome::Conflict => current matches Some(stored)
                && (stored.released || stored.has_native_pool),
            DetachedStoredHome::CheckRequest(original) => current matches Some(stored)
                && !stored.released && !stored.has_native_pool && !stored.has_receipt
                && stored.home == original,
            DetachedStoredHome::CheckReceipt(original) => current matches Some(stored)
                && !stored.released && !stored.has_native_pool && stored.has_receipt
                && stored.home == original,
        }
    }

    pub open spec fn detached_cleanup_member_rule(
        member: (&str, &str), retained: (&str, &str), matches: bool,
    ) -> bool {
        matches <==> (member.0@, member.1@) == (retained.0@, retained.1@)
    }
}
