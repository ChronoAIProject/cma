verus! {

pub open spec fn command_credit_preflight_rule<D, E>(
    kind: AgentOperationKind, receipt: Option<Result<Option<D>, E>>, read: bool,
) -> bool {
    read == (!(kind is Interrupt) && !(receipt matches Some(Ok(Some(_)))))
}

pub open spec fn command_credit_dispatch_rule(
    kind: AgentOperationKind, standing_installed: bool, read: bool,
) -> bool {
    read == (standing_installed && !(kind is Interrupt))
}

pub open spec fn command_credit_reservation_rule(
    requested: AgentOperationKind, replacement: Option<AgentOperationKind>,
    pending_startup: bool, standing_installed: bool, read: bool,
) -> bool {
    read == (standing_installed && !pending_startup && match replacement {
        Some(kind) => !(kind is Interrupt),
        None => !(requested is Interrupt),
    })
}

pub open spec fn lifecycle_credit_payer_rule<P, O>(
    parent: Option<P>, owner: O, payer: LifecycleCreditPayer<P, O>,
) -> bool {
    match parent {
        Some(id) => payer == LifecycleCreditPayer::Parent(id),
        None => payer == LifecycleCreditPayer::Owner(owner),
    }
}

pub open spec fn lifecycle_credit_session_rule<S, P, O>(
    port: Option<S>, parent: Option<P>, owner: O, read: Option<(S, LifecycleCreditPayer<P, O>)>,
) -> bool {
    match port {
        None => read is None,
        Some(port) => read matches Some((selected, payer))
            && selected == port && lifecycle_credit_payer_rule(parent, owner, payer),
    }
}

pub open spec fn lifecycle_credit_parent_row_rule<D, E>(
    read: Result<Option<D>, E>, row: Result<Result<D, ()>, E>,
) -> bool {
    match read {
        Ok(Some(actual)) => row == Ok(Ok(actual)),
        Ok(None) => row == Ok(Err(())),
        Err(error) => row == Err(error),
    }
}

pub open spec fn first_effect_credit_rule<R>(
    installed: bool, parent: Option<(R, &str)>, owner: &str, asked: FirstEffectCredit<R>,
) -> bool {
    match parent {
        _ if !installed => asked is Unasked,
        None => asked is MissingParent,
        Some((parent, payer)) => if payer@ == owner@ {
            asked == FirstEffectCredit::Check(parent)
        } else {
            asked is ForeignParent
        },
    }
}

pub open spec fn canary_credit_preflight_rule<F, D, E>(
    fresh: Option<F>, redemption: Option<Result<Option<D>, E>>, read: bool,
) -> bool {
    read == (fresh is Some && !(redemption matches Some(Ok(Some(_)))))
}

pub open spec fn new_credit_verdict_rule<E>(
    observed: Option<Result<CreditAdmission, E>>, result: Result<Result<(), NewCreditRefusal>, E>,
) -> bool {
    match observed {
        None | Some(Ok(CreditAdmission::Allowed)) => result == Ok(Ok(())),
        Some(Ok(CreditAdmission::Restricted)) => result == Ok(Err(NewCreditRefusal::Restricted)),
        Some(Ok(CreditAdmission::Unavailable)) => result == Ok(Err(NewCreditRefusal::Unavailable)),
        Some(Err(error)) => result == Err(error),
    }
}

}
