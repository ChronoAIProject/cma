use cma_auth::person_access::*;

#[test]
fn sign_in_precedes_kept_handle() {
    let choice = renewal(true, true);
    let fallback = renewal(false, true);
    assert!(matches!(fallback, Renewal::Handle));
    assert!(matches!(choice, Renewal::SignIn));
}

#[test]
fn a_renewable_row_can_outlive_its_short_token() {
    let expired = stored_access(true, Renewal::Absent, false);
    let retained = stored_access(true, Renewal::Handle, false);
    assert!(matches!(expired, StoredAccess::UsedUp));
    assert!(matches!(retained, StoredAccess::Working));
}

#[test]
fn a_job_without_a_session_continues_without_fetching() {
    for operation in [
        Operation::Create,
        Operation::Message,
        Operation::WaitingRead,
    ] {
        for standing in [
            AccountState::Open,
            AccountState::Closed,
            AccountState::Unread,
        ] {
            assert_eq!(
                access_step(
                    StoredAccess::Absent,
                    Caller::Away,
                    operation,
                    true,
                    standing
                ),
                AccessStep::Continue
            );
        }
        assert_eq!(
            access_step(
                StoredAccess::Absent,
                Caller::Person,
                operation,
                true,
                AccountState::Open
            ),
            AccessStep::Fetch
        );
    }
    let closed = access_step(
        StoredAccess::UsedUp,
        Caller::Person,
        Operation::WaitingRead,
        true,
        AccountState::Closed,
    );
    let own = access_step(
        StoredAccess::Absent,
        Caller::OwnKey,
        Operation::Create,
        true,
        AccountState::Open,
    );
    assert!(matches!(own, AccessStep::Continue));
    assert!(matches!(closed, AccessStep::Refuse));
}

#[test]
fn complete_access_requires_an_explicit_unlimited_reply() {
    let unknown = fetch_answer(405, None, false, None);
    let missing = fetch_answer(201, None, true, None);
    let good = fetch_answer(201, None, true, Some(false));
    assert!(matches!(unknown, FetchAnswer::NotKnown) && matches!(good, FetchAnswer::Fetched));
    assert!(matches!(missing, FetchAnswer::Unclear));
}

#[test]
fn a_poll_only_stops_for_a_closed_account() {
    let retry = after_fetch(Operation::WaitingRead, FetchAnswer::Unclear);
    let refuse = after_fetch(Operation::WaitingRead, FetchAnswer::AccountClosed);
    assert!(matches!(retry, AfterFetch::Continue));
    assert!(matches!(refuse, AfterFetch::Refuse));
}

#[test]
fn only_a_recent_offer_allows_an_ordinary_exchange() {
    let unknown = may_ask(OfferState::Unknown, 0);
    let off = may_ask(OfferState::Off, 0);
    let fresh = may_ask(OfferState::Offered, 0);
    let limit = may_ask(OfferState::Offered, 600_000_000_000);
    let stale = may_ask(OfferState::Offered, 600_000_000_001);
    assert!(!unknown && !off && fresh && limit && !stale);
}

#[test]
fn a_contradictory_grant_cannot_end_access() {
    let unclear = handle_answer(400, Some("invalid_grant"), true);
    let ended = handle_answer(400, Some("invalid_grant"), false);
    assert!(matches!(ended, HandleAnswer::Ended));
    assert!(matches!(unclear, HandleAnswer::Unclear));
}

#[test]
fn publication_keeps_the_existing_working_row() {
    let insert = fetched_handle(StoredAccess::Absent);
    let replace = fetched_handle(StoredAccess::UsedUp);
    let keep = fetched_handle(StoredAccess::Working);
    assert!(matches!(insert, FetchedHandle::Insert) && matches!(replace, FetchedHandle::Replace));
    assert!(matches!(keep, FetchedHandle::GiveBack));
}

#[test]
fn only_a_displaced_or_refused_write_returns_its_binding() {
    let pending = unconfirmed_write(
        "offered",
        Some(RowState::Absent),
        Some(RowState::Absent),
        None,
    );
    let refused = unconfirmed_write("offered", None, Some(RowState::Absent), None);
    let kept = unconfirmed_write(
        "offered",
        None,
        Some(RowState::Row {
            incarnation: "row",
            revision: 2,
        }),
        Some("offered"),
    );
    assert!(
        matches!(kept, UnconfirmedWrite::Stored) && matches!(refused, UnconfirmedWrite::GiveBack)
    );
    assert!(matches!(pending, UnconfirmedWrite::Leave));
    let row = RowState::Row {
        incarnation: "row",
        revision: 2,
    };
    for stored in [None, Some("other")] {
        assert_eq!(
            unconfirmed_write("offered", Some(RowState::Absent), Some(row), stored),
            UnconfirmedWrite::Leave
        );
        assert_eq!(
            unconfirmed_write("offered", None, Some(row), stored),
            UnconfirmedWrite::GiveBack
        );
    }
    assert_eq!(
        unconfirmed_write("offered", Some(row), Some(RowState::Absent), None),
        UnconfirmedWrite::GiveBack
    );
}

#[test]
fn only_an_ended_sign_in_can_hand_over() {
    let kept = ended_source(Renewal::SignIn, true);
    let clear = ended_source(Renewal::Handle, true);
    assert!(matches!(clear, EndedSource::Clear));
    assert!(matches!(kept, EndedSource::UseHandle));
}

#[test]
fn a_missing_service_is_named_after_access_exists() {
    for allowed in [None, Some(false), Some(true)] {
        assert_eq!(service_answer(false, allowed), ServiceAnswer::AskAccess);
    }
    assert_eq!(service_answer(true, Some(true)), ServiceAnswer::Continue);
    assert_eq!(service_answer(true, None), ServiceAnswer::Retry);
    let missing = service_answer(true, Some(false));
    assert!(matches!(missing, ServiceAnswer::NameService));
}

#[test]
fn publication_needs_the_same_live_mark() {
    assert!(may_publish("mark", Some("mark"), false));
    assert!(!may_publish("mark", Some("replacement"), false));
    assert!(!may_publish("mark", Some("mark"), true));
    assert!(!may_publish("mark", None, false));
}

#[test]
fn application_retirement_needs_every_fact_and_conclusive_owner_state() {
    for access in [
        None,
        Some(StoredAccess::Working),
        Some(StoredAccess::Absent),
        Some(StoredAccess::UsedUp),
    ] {
        for mask in 0..32 {
            assert_eq!(
                app_may_end_key(
                    mask & 1 != 0,
                    mask & 2 != 0,
                    mask & 4 != 0,
                    mask & 8 != 0,
                    mask & 16 != 0,
                    access
                ),
                mask == 31 && matches!(access, Some(StoredAccess::Absent | StoredAccess::UsedUp))
            );
        }
    }
}

#[test]
fn only_a_handle_without_its_token_is_incomplete() {
    assert!(complete_row(false, false));
    assert!(complete_row(false, true));
    assert!(complete_row(true, true));
    assert!(!complete_row(true, false));
}

#[test]
fn only_a_due_handle_takes_a_second_pass() {
    assert!(renew_again(Renewal::Handle, true));
    assert!(!renew_again(Renewal::Handle, false));
    assert!(!renew_again(Renewal::SignIn, true));
    assert!(!renew_again(Renewal::Absent, true));
}

#[test]
fn the_whole_access_response_is_required() {
    for lifetime in [0, 1, 300, 301, u64::MAX] {
        assert_eq!(
            complete_access(false, false, true, lifetime, true, 5, [true; 5], true),
            matches!(lifetime, 1 | 300)
        );
    }
    for index in 0..5 {
        let mut scopes = [true; 5];
        scopes[index] = false;
        assert!(!complete_access(
            false, false, true, 300, true, 5, scopes, true
        ));
    }
    assert!(!complete_access(
        true, false, true, 300, true, 5, [true; 5], true
    ));
    assert!(!complete_access(
        false, true, true, 300, true, 5, [true; 5], true
    ));
    assert!(!complete_access(
        false, false, false, 300, true, 5, [true; 5], true
    ));
    assert!(!complete_access(
        false, false, true, 300, false, 5, [true; 5], true
    ));
    assert!(!complete_access(
        false, false, true, 300, true, 6, [true; 5], true
    ));
    assert!(!complete_access(
        false, false, true, 300, true, 5, [true; 5], false
    ));
}

#[test]
fn even_an_invalid_token_field_contradicts_a_refusal() {
    assert!(token_evidence(
        200,
        Some(true),
        Some(true),
        None,
        Some(300),
        false
    ));
    assert!(token_evidence(
        200,
        Some(true),
        Some(true),
        Some(true),
        Some(1),
        false
    ));
    for lifetime in [None, Some(0), Some(301)] {
        assert!(!token_evidence(
            200,
            Some(true),
            Some(true),
            None,
            lifetime,
            false
        ));
    }
    assert!(!token_evidence(
        200,
        Some(true),
        Some(true),
        Some(false),
        Some(300),
        false
    ));
    assert!(!token_evidence(
        200,
        Some(true),
        Some(true),
        None,
        Some(300),
        true
    ));
    assert!(!token_evidence(400, None, None, None, None, false));
    for evidence in [
        token_evidence(400, Some(false), None, None, None, false),
        token_evidence(400, None, Some(false), None, None, false),
        token_evidence(400, None, None, Some(false), None, false),
        token_evidence(400, None, None, None, Some(0), false),
        token_evidence(400, None, None, None, None, true),
    ] {
        assert!(evidence);
        assert_eq!(
            handle_answer(400, Some("invalid_grant"), evidence),
            HandleAnswer::Unclear
        );
    }
}

#[test]
fn startup_keeps_the_binding_pair_or_the_exact_token_generation() {
    use AccessIdentity::*;
    let binding = Binding {
        id: &[1],
        key: &[2],
    };
    let token = Token {
        generation: 1,
        access: &[1],
    };
    let same = |a, b| same_access("owner", "owner", "row", "row", a, b);
    assert!(same(binding, binding));
    assert!(same(token, token));
    assert!(!same(binding, token));
    assert!(!same(token, binding));
    assert!(!same(
        binding,
        Binding {
            id: &[1],
            key: &[3]
        }
    ));
    assert!(!same(
        binding,
        Binding {
            id: &[2],
            key: &[2]
        }
    ));
    assert!(!same(
        token,
        Token {
            generation: 2,
            access: &[1]
        }
    ));
    assert!(!same(
        token,
        Token {
            generation: 1,
            access: &[2]
        }
    ));
    assert!(!same_access(
        "owner", "other", "row", "row", binding, binding
    ));
    assert!(!same_access("owner", "owner", "row", "new", token, token));
}

#[test]
fn a_local_failure_retries_until_an_attempt_or_permanent_damage() {
    assert_eq!(after_return(false, false, false), ErasureReturn::Retry);
    assert_eq!(after_return(false, false, true), ErasureReturn::Warn);
    assert_eq!(after_return(false, true, false), ErasureReturn::Continue);
    assert_eq!(after_return(true, false, false), ErasureReturn::Continue);
}
