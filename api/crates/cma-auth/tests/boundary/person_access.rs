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
fn consent_is_rechecked_immediately() {
    let held = may_ask(Some((FetchAnswer::NotKnown, 29)));
    let due = may_ask(Some((FetchAnswer::ConsentNeeded, 0)));
    assert!(!held);
    assert!(due);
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
