use cma_auth::{account_access_rules::*, owner_grant_fence::OwnerGrantCredential};
use cma_types::SubjectId;
use LookupRefusal::{Forbidden, Unauthorized, Unavailable};

#[test]
fn reader_preserves_credential_order_and_refusals() {
    let subject = &SubjectId::new("owner");
    let other = &SubjectId::new("other");
    let login = Login {
        subject,
        remaining: Some(1),
    };
    let browser = Reader {
        proof_required: false,
        resource_header: false,
        statement: None,
        verifier: true,
        bearer: None,
        trusted: false,
        cookie: Some("cookie"),
        identity: None,
        key: None,
        login: Some(Ok(Some(login))),
        owner: Some(Ok(Some(subject))),
    };
    let key = Reader {
        bearer: Some("nyx_a"),
        key: Some(Ok(Some((subject, Some("key"))))),
        ..browser
    };
    let signed = Reader {
        statement: Some(Some("statement")),
        identity: Some(StatementResult::Verified {
            subject,
            person: true,
        }),
        ..key
    };
    let creation_reader = creation_reader_decision(&Reader {
        proof_required: true,
        ..signed
    });
    assert_eq!(creation_reader, Err(Unauthorized));
    let creation_resource = creation_reader_decision(&Reader {
        proof_required: true,
        resource_header: true,
        ..browser
    });
    assert_eq!(creation_resource, Err(Unauthorized));
    let creation_header = creation_reader_decision(&Reader {
        statement: Some(None),
        ..signed
    });
    assert_eq!(creation_header, Err(Unauthorized));
    let creation_verifier = creation_reader_decision(&Reader {
        verifier: false,
        ..signed
    });
    assert_eq!(creation_verifier, Err(Unauthorized));
    let creation_rejected = creation_reader_decision(&Reader {
        identity: Some(StatementResult::Rejected),
        ..signed
    });
    assert_eq!(creation_rejected, Err(Unauthorized));
    let creation_provider_down = creation_reader_decision(&Reader {
        identity: Some(StatementResult::Unavailable),
        ..signed
    });
    assert_eq!(creation_provider_down, Err(Unavailable));
    let creation_nonperson = creation_reader_decision(&Reader {
        identity: Some(StatementResult::Verified {
            subject,
            person: false,
        }),
        owner: Some(Ok(None)),
        ..signed
    });
    assert_eq!(creation_nonperson, Err(Forbidden));
    let creation_statement_owner = creation_reader_decision(&Reader {
        owner: Some(Ok(Some(other))),
        ..signed
    });
    assert_eq!(creation_statement_owner, Err(Forbidden));
    let creation_statement_store = creation_reader_decision(&Reader {
        owner: Some(Err(())),
        ..signed
    });
    assert_eq!(creation_statement_store, Err(Unavailable));
    let creation_bearer = creation_reader_decision(&Reader {
        bearer: Some("other"),
        ..key
    });
    assert_eq!(creation_bearer, Err(Forbidden));
    let creation_key_read = creation_reader_decision(&Reader {
        key: Some(Err(())),
        ..key
    });
    assert_eq!(creation_key_read, Err(Unavailable));
    let creation_key_missing = creation_reader_decision(&Reader {
        key: Some(Ok(None)),
        ..key
    });
    assert_eq!(creation_key_missing, Err(Unauthorized));
    let creation_key_binding = creation_reader_decision(&Reader {
        key: Some(Ok(Some((subject, None)))),
        ..key
    });
    assert_eq!(creation_key_binding, Err(Forbidden));
    let creation_key_store = creation_reader_decision(&Reader {
        owner: Some(Err(())),
        ..key
    });
    assert_eq!(creation_key_store, Err(Unavailable));
    let creation_key_owner = creation_reader_decision(&Reader {
        owner: Some(Ok(Some(other))),
        ..key
    });
    assert_eq!(creation_key_owner, Err(Forbidden));
    let creation_key_no_owner = creation_reader_decision(&Reader {
        owner: Some(Ok(None)),
        ..key
    });
    assert_eq!(creation_key_no_owner, Err(Forbidden));
    let creation_trusted = creation_reader_decision(&Reader {
        trusted: true,
        ..browser
    });
    assert_eq!(creation_trusted, Err(Unauthorized));
    let creation_cookie = creation_reader_decision(&Reader {
        cookie: None,
        ..browser
    });
    assert_eq!(creation_cookie, Err(Unauthorized));
    let creation_login_read = creation_reader_decision(&Reader {
        login: Some(Err(())),
        ..browser
    });
    assert_eq!(creation_login_read, Err(Unavailable));
    let creation_login_missing = creation_reader_decision(&Reader {
        login: Some(Ok(None)),
        ..browser
    });
    assert_eq!(creation_login_missing, Err(Unauthorized));
    let creation_login_expired = creation_reader_decision(&Reader {
        login: Some(Ok(Some(Login {
            subject,
            remaining: Some(0),
        }))),
        ..browser
    });
    assert_eq!(creation_login_expired, Err(Unauthorized));
    let creation_browser_store = creation_reader_decision(&Reader {
        owner: Some(Err(())),
        ..browser
    });
    assert_eq!(creation_browser_store, Err(Unavailable));
    let creation_browser_missing = creation_reader_decision(&Reader {
        owner: Some(Ok(None)),
        ..browser
    });
    assert_eq!(creation_browser_missing, Err(Unauthorized));
    let creation_browser_owner = creation_reader_decision(&Reader {
        owner: Some(Ok(Some(other))),
        ..browser
    });
    assert_eq!(creation_browser_owner, Err(Unavailable));
    let statement_selected = creation_reader_decision(&Reader {
        identity: None,
        ..signed
    });
    assert_eq!(
        statement_selected,
        Ok(ReaderAction::VerifyStatement("statement"))
    );
    let key_selected = creation_reader_decision(&Reader { key: None, ..key });
    assert_eq!(key_selected, Ok(ReaderAction::ResolveKey));
    let browser_selected = creation_reader_decision(&Reader {
        login: None,
        ..browser
    });
    assert_eq!(browser_selected, Ok(ReaderAction::ReadLogin("cookie")));
    let owner_selected = creation_reader_decision(&Reader {
        owner: None,
        ..browser
    });
    assert_eq!(owner_selected, Ok(ReaderAction::ReadOwner(subject)));
    let signed_person = creation_reader_decision(&Reader {
        owner: Some(Ok(None)),
        ..signed
    });
    assert_eq!(signed_person, Ok(ReaderAction::ReadyStatement));
    let signed_owner = creation_reader_decision(&signed);
    assert_eq!(signed_owner, Ok(ReaderAction::ReadyStatement));
    let direct_key = creation_reader_decision(&key);
    assert_eq!(direct_key, Ok(ReaderAction::ReadyKey));
    let session = creation_reader_decision(&browser);
    assert_eq!(session, Ok(ReaderAction::ReadyBrowser));
}

#[test]
fn owner_requires_usable_tokens_and_intersected_grants() {
    let live = OwnerGrantCredential {
        access_token: "a",
        remaining_nanos: Some(1),
    };
    let expired = OwnerGrantCredential {
        access_token: "a",
        remaining_nanos: Some(0),
    };
    let blank = OwnerGrantCredential {
        access_token: "",
        remaining_nanos: Some(1),
    };
    let grant = Some(Ok(Some(OwnerGrant {
        personal: true,
        sandbox: true,
    })));
    let creation_owner = creation_stored_owner(
        Some(&live),
        Some(Ok(Some(OwnerGrant {
            personal: true,
            sandbox: false,
        }))),
        Some(true),
    );
    assert_eq!(creation_owner, Err(Forbidden));
    let creation_tokens_missing = creation_stored_owner(None, grant, None);
    assert_eq!(creation_tokens_missing, Err(Unavailable));
    let creation_tokens_expired = creation_stored_owner(Some(&expired), grant, None);
    assert_eq!(creation_tokens_expired, Err(Unavailable));
    let creation_tokens_blank = creation_stored_owner(Some(&blank), grant, None);
    assert_eq!(creation_tokens_blank, Err(Unavailable));
    let creation_provider_failure = creation_stored_owner(Some(&live), Some(Err(())), None);
    assert_eq!(creation_provider_failure, Err(Unavailable));
    let creation_provider_absent = creation_stored_owner(Some(&live), Some(Ok(None)), None);
    assert_eq!(creation_provider_absent, Err(Forbidden));
    let creation_personal = creation_stored_owner(
        Some(&live),
        Some(Ok(Some(OwnerGrant {
            personal: false,
            sandbox: true,
        }))),
        None,
    );
    assert_eq!(creation_personal, Err(Forbidden));
    let creation_ceiling = creation_stored_owner(Some(&live), grant, Some(false));
    assert_eq!(creation_ceiling, Err(Forbidden));
    let preflight = creation_stored_owner(Some(&live), None, Some(false));
    assert_eq!(preflight, Ok(OwnerAction::VerifyProvider));
    let unrestricted = creation_stored_owner(Some(&live), grant, None);
    assert_eq!(unrestricted, Ok(OwnerAction::Ready));
    let permitted = creation_stored_owner(Some(&live), grant, Some(true));
    assert_eq!(permitted, Ok(OwnerAction::Ready));
    let precedence = creation_stored_owner(Some(&expired), Some(Ok(None)), Some(false));
    assert_eq!(precedence, Err(Unavailable));
}

#[test]
fn standing_rechecks_custody_and_expiry_in_order() {
    let subject = &SubjectId::new("owner");
    let other = &SubjectId::new("other");
    let id = &[1u8; 32];
    let different = &[2u8; 32];
    let login = Login {
        subject,
        remaining: Some(1),
    };
    let session = SessionLogin {
        expected_id: id,
        actual_id: id,
        expected_subject: subject,
        login,
        has_current_owner: true,
    };
    let browser = Standing {
        initial: Some(Some(1)),
        ceiling: Some(true),
        has_owner: true,
        has_session: true,
        owner_check: Some(Ok(())),
        standing: Some(Ok(false)),
        session: Some(Ok(Some(session))),
        custody: Some(Ok(())),
        statement_owner: None,
        final_expiry: Some(Some(Some(1))),
    };
    let owner = Standing {
        has_session: false,
        ..browser
    };
    let statement = Standing {
        has_owner: false,
        statement_owner: Some(Ok(None)),
        ..owner
    };
    let initial_expired = creation_standing(&Standing {
        initial: Some(Some(0)),
        owner_check: Some(Err(Unavailable)),
        ..browser
    });
    assert_eq!(initial_expired, Err(Forbidden));
    let creation_initial_limit = creation_standing(&Standing {
        ceiling: Some(false),
        owner_check: Some(Err(Unavailable)),
        ..browser
    });
    assert_eq!(creation_initial_limit, Err(Forbidden));
    let creation_owner_refusal = creation_standing(&Standing {
        owner_check: Some(Err(Unavailable)),
        standing: Some(Ok(true)),
        ..browser
    });
    assert_eq!(creation_owner_refusal, Err(Unavailable));
    let creation_standing_failure = creation_standing(&Standing {
        standing: Some(Err(())),
        session: Some(Ok(None)),
        ..browser
    });
    assert_eq!(creation_standing_failure, Err(Unavailable));
    let creation_erasing = creation_standing(&Standing {
        standing: Some(Ok(true)),
        custody: Some(Err(())),
        ..browser
    });
    assert_eq!(creation_erasing, Err(Forbidden));
    let creation_session_read = creation_standing(&Standing {
        session: Some(Err(())),
        ..browser
    });
    assert_eq!(creation_session_read, Err(Unavailable));
    let creation_session_missing = creation_standing(&Standing {
        session: Some(Ok(None)),
        ..browser
    });
    assert_eq!(creation_session_missing, Err(Forbidden));
    let creation_session_id = creation_standing(&Standing {
        session: Some(Ok(Some(SessionLogin {
            actual_id: different,
            ..session
        }))),
        ..browser
    });
    assert_eq!(creation_session_id, Err(Forbidden));
    let creation_session_subject = creation_standing(&Standing {
        session: Some(Ok(Some(SessionLogin {
            expected_subject: other,
            ..session
        }))),
        ..browser
    });
    assert_eq!(creation_session_subject, Err(Forbidden));
    let creation_session_expiry = creation_standing(&Standing {
        session: Some(Ok(Some(SessionLogin {
            login: Login {
                subject,
                remaining: Some(0),
            },
            ..session
        }))),
        ..browser
    });
    assert_eq!(creation_session_expiry, Err(Forbidden));
    let creation_session_owner = creation_standing(&Standing {
        session: Some(Ok(Some(SessionLogin {
            has_current_owner: false,
            ..session
        }))),
        ..browser
    });
    assert_eq!(creation_session_owner, Err(Unavailable));
    let creation_session_custody = creation_standing(&Standing {
        custody: Some(Err(())),
        ..browser
    });
    assert_eq!(creation_session_custody, Err(Unavailable));
    let creation_owner_custody = creation_standing(&Standing {
        custody: Some(Err(())),
        ..owner
    });
    assert_eq!(creation_owner_custody, Err(Unavailable));
    let creation_new_signin = creation_standing(&Standing {
        statement_owner: Some(Ok(Some(()))),
        ..statement
    });
    assert_eq!(creation_new_signin, Err(Unavailable));
    let creation_statement_recheck = creation_standing(&Standing {
        statement_owner: Some(Err(())),
        ..statement
    });
    assert_eq!(creation_statement_recheck, Err(Unavailable));
    let creation_final_expiry = creation_standing(&Standing {
        final_expiry: Some(Some(None)),
        ..browser
    });
    assert_eq!(creation_final_expiry, Err(Forbidden));
    let owner_first = creation_standing(&Standing {
        owner_check: None,
        ..browser
    });
    assert_eq!(owner_first, Ok(StandingAction::VerifyOwner));
    let standing_next = creation_standing(&Standing {
        standing: None,
        ..browser
    });
    assert_eq!(standing_next, Ok(StandingAction::ReadStanding));
    let session_next = creation_standing(&Standing {
        session: None,
        ..browser
    });
    assert_eq!(session_next, Ok(StandingAction::ReadSession));
    let browser_custody = creation_standing(&Standing {
        custody: None,
        ..browser
    });
    assert_eq!(browser_custody, Ok(StandingAction::CheckSessionCustody));
    let owner_custody = creation_standing(&Standing {
        custody: None,
        ..owner
    });
    assert_eq!(owner_custody, Ok(StandingAction::CheckOwnerCustody));
    let statement_recheck = creation_standing(&Standing {
        statement_owner: None,
        ..statement
    });
    assert_eq!(statement_recheck, Ok(StandingAction::RecheckStatement));
    let check_clock = creation_standing(&Standing {
        final_expiry: None,
        ..browser
    });
    assert_eq!(check_clock, Ok(StandingAction::CheckExpiry));
    let live_browser = creation_standing(&browser);
    assert_eq!(live_browser, Ok(StandingAction::Ready));
    let live_owner = creation_standing(&Standing {
        initial: None,
        final_expiry: Some(None),
        ..owner
    });
    assert_eq!(live_owner, Ok(StandingAction::Ready));
    let live_statement = creation_standing(&statement);
    assert_eq!(live_statement, Ok(StandingAction::Ready));
}
