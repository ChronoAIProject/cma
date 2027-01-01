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

    pub open spec fn startup_child_rule(
        parent: (&str, &str, Option<&str>), agent: (&str, &str, Option<&str>), status: AgentStatus,
        lease_matches: bool, receipt: (&str, Option<&str>, bool), admitted: bool,
    ) -> bool {
        admitted <==> {
            &&& startup_lineage_rule(parent, agent, status, true)
            &&& lease_matches
            &&& startup_receipt_rule(receipt.0, receipt.1, receipt.2, true)
        }
    }

    pub open spec fn startup_failure_class_rule(
        route: StartupFailureRoute, no_runtime_effects: bool, result: Result<Option<&'static str>, ()>,
    ) -> bool {
        match route {
            StartupFailureRoute::Original => result == Ok::<Option<&'static str>, ()>(None),
            StartupFailureRoute::RequireNoRuntimeEffects { class } => {
                &&& (result is Ok) <==> no_runtime_effects
                &&& result matches Ok(chosen) ==> chosen == Some(class)
            },
            StartupFailureRoute::Conflict => result is Err,
        }
    }

    #[verifier::prophetic]
    pub open spec fn detached_home_step_rule<H, Q, P, F: FnOnce(&H, Q) -> bool, G: FnOnce(&H, P) -> bool>(
        stored: DetachedStoredHome<H>, request: Q, receipt: P, same_request: F, same_receipt: G,
        step: DetachedHomeStep<H>,
    ) -> bool {
        match stored {
            DetachedStoredHome::Install => step is Install,
            DetachedStoredHome::CheckRequest(home) => exists|same: bool|
                #[trigger] same_request.ensures((&home, request), same)
                    && (if same { step == DetachedHomeStep::Bind(home) } else { step is Conflict }),
            DetachedStoredHome::CheckReceipt(home) => exists|same: bool|
                #[trigger] same_receipt.ensures((&home, receipt), same)
                    && (if same { step is Keep } else { step is Conflict }),
            DetachedStoredHome::Conflict => step is Conflict,
        }
    }

    pub open spec fn same_cleanup_member(member: (&str, &str), retained: (&str, &str)) -> bool {
        member.0@ == retained.0@ && member.1@ == retained.1@
    }

    pub open spec fn lists_cleanup_member(members: Seq<(&str, &str)>, retained: (&str, &str)) -> bool {
        exists|i: int| 0 <= i < members.len() && same_cleanup_member(#[trigger] members[i], retained)
    }

    #[verifier::prophetic]
    pub open spec fn detached_cleanup_rule<C, O, F: FnOnce(C, O) -> bool>(
        cleanup: Option<(C, &[(&str, &str)])>, origin: O, retained: (&str, &str), same_claim: F, admitted: bool,
    ) -> bool {
        match cleanup {
            None => !admitted,
            Some((claim, members)) => exists|same: bool| #[trigger] same_claim.ensures((claim, origin), same)
                && (admitted <==> same && lists_cleanup_member(members@, retained)),
        }
    }

    #[verifier::prophetic]
    pub open spec fn home_cleanup_target_rule<C, N, F: FnOnce(&C, &N) -> bool>(
        cleanup: Option<C>, native: Option<N>, same_request: F, target: Result<Option<(N, C)>, ()>,
    ) -> bool {
        match (cleanup, native) {
            (None, _) => target == Ok::<Option<(N, C)>, ()>(None),
            (Some(cleanup), Some(native)) => exists|same: bool|
                #[trigger] same_request.ensures((&cleanup, &native), same)
                    && (if same { target == Ok::<Option<(N, C)>, ()>(Some((native, cleanup))) } else { target == Err::<Option<(N, C)>, ()>(()) }),
            (Some(_), None) => target == Err::<Option<(N, C)>, ()>(()),
        }
    }

    #[verifier::prophetic]
    pub open spec fn detached_home_step_one_answer<H, Q, P, F: FnOnce(&H, Q) -> bool, G: FnOnce(&H, P) -> bool>(
        stored: DetachedStoredHome<H>, request: Q, receipt: P, same_request: F, same_receipt: G,
    ) -> bool {
        match stored {
            DetachedStoredHome::CheckRequest(home) => {
                &&& same_request.requires((&home, request))
                &&& exists |answer: bool| #[trigger] same_request.ensures((&home, request), answer)
                &&& forall |one: bool, other: bool|
                    #[trigger] same_request.ensures((&home, request), one) && #[trigger] same_request.ensures((&home, request), other)
                        ==> one == other
            },
            DetachedStoredHome::CheckReceipt(home) => {
                &&& same_receipt.requires((&home, receipt))
                &&& exists |answer: bool| #[trigger] same_receipt.ensures((&home, receipt), answer)
                &&& forall |one: bool, other: bool|
                    #[trigger] same_receipt.ensures((&home, receipt), one) && #[trigger] same_receipt.ensures((&home, receipt), other)
                        ==> one == other
            },
            _ => true,
        }
    }

    #[verifier::prophetic]
    pub open spec fn detached_cleanup_admitted_one_answer<C, O, F: FnOnce(C, O) -> bool>(
        cleanup: Option<(C, &[(&str, &str)])>, origin: O, same_claim: F,
    ) -> bool {
        match cleanup {
            Some((claim, _)) => {
                &&& same_claim.requires((claim, origin))
                &&& exists |answer: bool| #[trigger] same_claim.ensures((claim, origin), answer)
                &&& forall |one: bool, other: bool|
                    #[trigger] same_claim.ensures((claim, origin), one) && #[trigger] same_claim.ensures((claim, origin), other)
                        ==> one == other
            },
            _ => true,
        }
    }

    #[verifier::prophetic]
    pub open spec fn home_cleanup_target_one_answer<C, N, F: FnOnce(&C, &N) -> bool>(
        cleanup: Option<C>, native: Option<N>, same_request: F,
    ) -> bool {
        match (cleanup, native) {
            (Some(recorded), Some(pool)) => {
                &&& same_request.requires((&recorded, &pool))
                &&& exists |answer: bool| #[trigger] same_request.ensures((&recorded, &pool), answer)
                &&& forall |one: bool, other: bool|
                    #[trigger] same_request.ensures((&recorded, &pool), one) && #[trigger] same_request.ensures((&recorded, &pool), other)
                        ==> one == other
            },
            _ => true,
        }
    }
}
