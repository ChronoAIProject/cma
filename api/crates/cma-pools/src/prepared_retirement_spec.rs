verus! {

pub open spec fn retirement_gate_rule(state: WarmSandboxState, gate: RetirementGate) -> bool {
    match gate {
        RetirementGate::Ended => state is Retired,
        RetirementGate::Start => state is Retiring,
        RetirementGate::NotRetiring => !(state is Retired || state is Retiring),
    }
}

pub open spec fn owner_known(home: Option<RetiringHome>) -> bool {
    home matches Some(home) ==> home.owned
}

pub open spec fn home_cleanup_rule(home: Option<RetiringHome>, cleanup: HomeCleanup) -> bool {
    cleanup == if home is None {
        HomeCleanup::Nothing
    } else if !owner_known(home) {
        HomeCleanup::OwnerUnknown
    } else {
        HomeCleanup::CleanUp { reads_again: home->0.planned && !home->0.cleaned }
    }
}

pub open spec fn cleanup_read_rule(unavailable: bool, expired: bool, repeats: bool) -> bool {
    repeats <==> unavailable && !expired
}

}
