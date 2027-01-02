use cma_operation_runner::fenced_timeout::restart_dispatch_rules::*;

#[test]
fn restart_checks_credit_before_a_fresh_pin() {
    let mut facts = DispatchFacts::<u8, u8, u8> {
        fence: None,
        owner_fenced: false,
        row: None,
        runtime: None,
        stored: None,
        credit: None,
        pin: None,
        matches: None,
        written: None,
    };
    assert_eq!(dispatch_step(&facts), DispatchStep::CheckFence);
    facts.fence = Some(false);
    assert_eq!(dispatch_step(&facts), DispatchStep::Unchanged);
    facts.fence = Some(true);
    assert_eq!(dispatch_step(&facts), DispatchStep::FenceOwner);
    facts.owner_fenced = true;
    assert_eq!(dispatch_step(&facts), DispatchStep::ReadRow);
    facts.row = Some(None);
    assert_eq!(dispatch_step(&facts), DispatchStep::Unchanged);
    facts.row = Some(Some(&1));
    assert_eq!(dispatch_step(&facts), DispatchStep::CheckRuntime(&1));
    facts.runtime = Some(false);
    assert_eq!(dispatch_step(&facts), DispatchStep::Conflict);
    facts.runtime = Some(true);
    assert_eq!(dispatch_step(&facts), DispatchStep::CheckCredit);
    facts.credit = Some(false);
    facts.pin = Some(&2);
    facts.matches = Some(false);
    assert_eq!(dispatch_step(&facts), DispatchStep::CreditRestricted);
    facts.credit = Some(true);
    assert_eq!(dispatch_step(&facts), DispatchStep::Conflict);
    facts.pin = None;
    facts.matches = None;
    assert_eq!(dispatch_step(&facts), DispatchStep::Create);
    facts.stored = Some(&3);
    facts.credit = None;
    assert_eq!(dispatch_step(&facts), DispatchStep::Decode(&3));
    facts.pin = Some(&2);
    assert_eq!(dispatch_step(&facts), DispatchStep::CheckPin(&2));
    facts.matches = Some(true);
    assert_eq!(dispatch_step(&facts), DispatchStep::Write(&2));
    facts.written = Some(false);
    assert_eq!(dispatch_step(&facts), DispatchStep::Unchanged);
    facts.written = Some(true);
    assert_eq!(dispatch_step(&facts), DispatchStep::Pinned(&2));
}
