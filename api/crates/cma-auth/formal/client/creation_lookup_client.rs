use cma_auth::{account_access_rules::*, owner_grant_fence::OwnerGrantCredential};
use cma_types::SubjectId;
use LookupRefusal::{Forbidden, Unauthorized, Unavailable};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn reader_preserves_credential_order_and_refusals(
    subject: &SubjectId, other: &SubjectId, key_token: &str, other_token: &str,
)
    requires
        subject.0@ != other.0@,
        key_token.spec_bytes().len() >= 4,
        key_token.spec_bytes().take(4) =~= seq![b'n', b'y', b'x', b'_'],
        other_token.spec_bytes().len() > 0,
        other_token.spec_bytes()[0] != b'n',
{
    assert(cma_auth::rules::agent_key_prefix_rule(key_token.spec_bytes()));
    assert(!cma_auth::rules::agent_key_prefix_rule(other_token.spec_bytes()));
    let login = Login { subject, remaining: Some(1) };
    let browser = Reader {
        proof_required: false, resource_header: false, statement: None, verifier: true,
        bearer: None, trusted: false, cookie: Some("cookie"), identity: None, key: None,
        login: Some(Ok(Some(login))), owner: Some(Ok(Some(subject))),
    };
    let key = Reader {
        bearer: Some(key_token), key: Some(Ok(Some((subject, Some("key"))))), ..browser
    };
    let signed = Reader {
        statement: Some(Some("statement")),
        identity: Some(StatementResult::Verified { subject, person: true }),
        ..key
    };
    let creation_reader = creation_reader_decision(&Reader { proof_required: true, ..signed });
    assert(creation_reader == Err(Unauthorized)); // checks creation_reader_rule as creation-reader with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals
    let creation_resource = creation_reader_decision(&Reader { proof_required: true, resource_header: true, ..browser });
    assert(creation_resource == Err(Unauthorized)); // checks creation_reader_rule as creation-resource with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_header = creation_reader_decision(&Reader { statement: Some(None), ..signed });
    assert(creation_header == Err(Unauthorized)); // checks creation_reader_rule as creation-header with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_verifier = creation_reader_decision(&Reader { verifier: false, ..signed });
    assert(creation_verifier == Err(Unauthorized)); // checks creation_reader_rule as creation-verifier with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_rejected = creation_reader_decision(&Reader { identity: Some(StatementResult::Rejected), ..signed });
    assert(creation_rejected == Err(Unauthorized)); // checks creation_reader_rule as creation-rejected with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_provider_down = creation_reader_decision(&Reader { identity: Some(StatementResult::Unavailable), ..signed });
    assert(creation_provider_down == Err(Unavailable)); // checks creation_reader_rule as creation-provider-down with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_nonperson = creation_reader_decision(&Reader { identity: Some(StatementResult::Verified { subject, person: false }), owner: Some(Ok(None)), ..signed });
    assert(creation_nonperson == Err(Forbidden)); // checks creation_reader_rule as creation-nonperson with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_statement_owner = creation_reader_decision(&Reader { owner: Some(Ok(Some(other))), ..signed });
    assert(creation_statement_owner == Err(Forbidden)); // checks creation_reader_rule as creation-statement-owner with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_statement_store = creation_reader_decision(&Reader { owner: Some(Err(())), ..signed });
    assert(creation_statement_store == Err(Unavailable)); // checks creation_reader_rule as creation-statement-store with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_bearer = creation_reader_decision(&Reader { bearer: Some(other_token), ..key });
    assert(creation_bearer == Err(Forbidden)); // checks creation_reader_rule as creation-bearer with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_key_read = creation_reader_decision(&Reader { key: Some(Err(())), ..key });
    assert(creation_key_read == Err(Unavailable)); // checks creation_reader_rule as creation-key-read with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_key_missing = creation_reader_decision(&Reader { key: Some(Ok(None)), ..key });
    assert(creation_key_missing == Err(Unauthorized)); // checks creation_reader_rule as creation-key-missing with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_key_binding = creation_reader_decision(&Reader { key: Some(Ok(Some((subject, None)))), ..key });
    assert(creation_key_binding == Err(Forbidden)); // checks creation_reader_rule as creation-key-binding with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_key_store = creation_reader_decision(&Reader { owner: Some(Err(())), ..key });
    assert(creation_key_store == Err(Unavailable)); // checks creation_reader_rule as creation-key-store with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_key_owner = creation_reader_decision(&Reader { owner: Some(Ok(Some(other))), ..key });
    assert(creation_key_owner == Err(Forbidden)); // checks creation_reader_rule as creation-key-owner with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_key_no_owner = creation_reader_decision(&Reader { owner: Some(Ok(None)), ..key });
    assert(creation_key_no_owner == Err(Forbidden)); // checks creation_reader_rule as creation-key-no-owner with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_trusted = creation_reader_decision(&Reader { trusted: true, ..browser });
    assert(creation_trusted == Err(Unauthorized)); // checks creation_reader_rule as creation-trusted with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_cookie = creation_reader_decision(&Reader { cookie: None, ..browser });
    assert(creation_cookie == Err(Unauthorized)); // checks creation_reader_rule as creation-cookie with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_login_read = creation_reader_decision(&Reader { login: Some(Err(())), ..browser });
    assert(creation_login_read == Err(Unavailable)); // checks creation_reader_rule as creation-login-read with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_login_missing = creation_reader_decision(&Reader { login: Some(Ok(None)), ..browser });
    assert(creation_login_missing == Err(Unauthorized)); // checks creation_reader_rule as creation-login-missing with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_login_expired = creation_reader_decision(&Reader { login: Some(Ok(Some(Login { subject, remaining: Some(0) }))), ..browser });
    assert(creation_login_expired == Err(Unauthorized)); // checks creation_reader_rule as creation-login-expired with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_browser_store = creation_reader_decision(&Reader { owner: Some(Err(())), ..browser });
    assert(creation_browser_store == Err(Unavailable)); // checks creation_reader_rule as creation-browser-store with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_browser_missing = creation_reader_decision(&Reader { owner: Some(Ok(None)), ..browser });
    assert(creation_browser_missing == Err(Unauthorized)); // checks creation_reader_rule as creation-browser-missing with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let creation_browser_owner = creation_reader_decision(&Reader { owner: Some(Ok(Some(other))), ..browser });
    assert(creation_browser_owner == Err(Unavailable)); // checks creation_reader_rule as creation-browser-owner with creation_lookup_client::reader_preserves_credential_order_and_refusals in creation_lookup::reader_preserves_credential_order_and_refusals definition of account_access_rules::creation_reader_decision
    let statement_selected = creation_reader_decision(&Reader { identity: None, ..signed });
    assert(statement_selected == Ok(ReaderAction::VerifyStatement("statement")));
    let key_selected = creation_reader_decision(&Reader { key: None, ..key });
    assert(key_selected == Ok(ReaderAction::ResolveKey));
    let browser_selected = creation_reader_decision(&Reader { login: None, ..browser });
    assert(browser_selected == Ok(ReaderAction::ReadLogin("cookie")));
    let owner_selected = creation_reader_decision(&Reader { owner: None, ..browser });
    assert(owner_selected == Ok(ReaderAction::ReadOwner(subject)));
    let signed_person = creation_reader_decision(&Reader { owner: Some(Ok(None)), ..signed });
    assert(signed_person == Ok(ReaderAction::ReadyStatement));
    let signed_owner = creation_reader_decision(&signed);
    assert(signed_owner == Ok(ReaderAction::ReadyStatement));
    let direct_key = creation_reader_decision(&key);
    assert(direct_key == Ok(ReaderAction::ReadyKey));
    let session = creation_reader_decision(&browser);
    assert(session == Ok(ReaderAction::ReadyBrowser));
}

pub fn owner_requires_usable_tokens_and_intersected_grants(token: &str)
    requires token@.len() > 0, !token@[0].is_whitespace(),
{
    proof { reveal_strlit(""); }
    let live = OwnerGrantCredential { access_token: token, remaining_nanos: Some(1) };
    let expired = OwnerGrantCredential { access_token: token, remaining_nanos: Some(0) };
    let blank = OwnerGrantCredential { access_token: "", remaining_nanos: Some(1) };
    let grant = Some(Ok(Some(OwnerGrant { personal: true, sandbox: true })));
    let creation_owner = creation_stored_owner(Some(&live), Some(Ok(Some(OwnerGrant { personal: true, sandbox: false }))), Some(true));
    assert(creation_owner == Err(Forbidden)) by { // checks creation_stored_owner_rule as creation-owner with creation_lookup_client::owner_requires_usable_tokens_and_intersected_grants in creation_lookup::owner_requires_usable_tokens_and_intersected_grants
        assert(live.access_token@[0] == token@[0]);
        assert(exists |i: int| 0 <= i < live.access_token@.len()
            && !(#[trigger] live.access_token@[i]).is_whitespace()) by {
            assert(live.access_token@.len() > 0 && !live.access_token@[0].is_whitespace());
        }
    }
    let creation_tokens_missing = creation_stored_owner(None, grant, None);
    assert(creation_tokens_missing == Err(Unavailable)); // checks creation_stored_owner_rule as creation-tokens-missing with creation_lookup_client::owner_requires_usable_tokens_and_intersected_grants in creation_lookup::owner_requires_usable_tokens_and_intersected_grants definition of account_access_rules::creation_stored_owner
    let creation_tokens_expired = creation_stored_owner(Some(&expired), grant, None);
    assert(creation_tokens_expired == Err(Unavailable)); // checks creation_stored_owner_rule as creation-tokens-expired with creation_lookup_client::owner_requires_usable_tokens_and_intersected_grants in creation_lookup::owner_requires_usable_tokens_and_intersected_grants definition of account_access_rules::creation_stored_owner
    let creation_tokens_blank = creation_stored_owner(Some(&blank), grant, None);
    assert(creation_tokens_blank == Err(Unavailable)); // checks creation_stored_owner_rule as creation-tokens-blank with creation_lookup_client::owner_requires_usable_tokens_and_intersected_grants in creation_lookup::owner_requires_usable_tokens_and_intersected_grants definition of account_access_rules::creation_stored_owner
    let creation_provider_failure = creation_stored_owner(Some(&live), Some(Err(())), None);
    assert(creation_provider_failure == Err(Unavailable)); // checks creation_stored_owner_rule as creation-provider-failure with creation_lookup_client::owner_requires_usable_tokens_and_intersected_grants in creation_lookup::owner_requires_usable_tokens_and_intersected_grants definition of account_access_rules::creation_stored_owner
    let creation_provider_absent = creation_stored_owner(Some(&live), Some(Ok(None)), None);
    assert(creation_provider_absent == Err(Forbidden)); // checks creation_stored_owner_rule as creation-provider-absent with creation_lookup_client::owner_requires_usable_tokens_and_intersected_grants in creation_lookup::owner_requires_usable_tokens_and_intersected_grants definition of account_access_rules::creation_stored_owner
    let creation_personal = creation_stored_owner(Some(&live), Some(Ok(Some(OwnerGrant { personal: false, sandbox: true }))), None);
    assert(creation_personal == Err(Forbidden)); // checks creation_stored_owner_rule as creation-personal with creation_lookup_client::owner_requires_usable_tokens_and_intersected_grants in creation_lookup::owner_requires_usable_tokens_and_intersected_grants definition of account_access_rules::creation_stored_owner
    let creation_ceiling = creation_stored_owner(Some(&live), grant, Some(false));
    assert(creation_ceiling == Err(Forbidden)); // checks creation_stored_owner_rule as creation-ceiling with creation_lookup_client::owner_requires_usable_tokens_and_intersected_grants in creation_lookup::owner_requires_usable_tokens_and_intersected_grants definition of account_access_rules::creation_stored_owner
    let preflight = creation_stored_owner(Some(&live), None, Some(false));
    assert(preflight == Ok(OwnerAction::VerifyProvider));
    let unrestricted = creation_stored_owner(Some(&live), grant, None);
    assert(unrestricted == Ok(OwnerAction::Ready));
    let permitted = creation_stored_owner(Some(&live), grant, Some(true));
    assert(permitted == Ok(OwnerAction::Ready));
    let precedence = creation_stored_owner(Some(&expired), Some(Ok(None)), Some(false));
    assert(precedence == Err(Unavailable));
}

pub fn standing_rechecks_custody_and_expiry_in_order(subject: &SubjectId, other: &SubjectId, id: &[u8; 32], different: &[u8; 32])
    requires subject.0@ != other.0@, id@ != different@,
{
    let login = Login { subject, remaining: Some(1) };
    let session = SessionLogin {
        expected_id: id, actual_id: id, expected_subject: subject, login, has_current_owner: true,
    };
    let browser = Standing {
        initial: Some(Some(1)), ceiling: Some(true), has_owner: true, has_session: true,
        owner_check: Some(Ok(())), standing: Some(Ok(false)), session: Some(Ok(Some(session))),
        custody: Some(Ok(())), statement_owner: None, final_expiry: Some(Some(Some(1))),
    };
    let owner = Standing { has_session: false, ..browser };
    let statement = Standing { has_owner: false, statement_owner: Some(Ok(None)), ..owner };
    let initial_expired = creation_standing(&Standing { initial: Some(Some(0)), owner_check: Some(Err(Unavailable)), ..browser });
    assert(initial_expired == Err(Forbidden)); // checks creation_standing_rule as creation-standing with creation_lookup_client::standing_rechecks_custody_and_expiry_in_order in creation_lookup::standing_rechecks_custody_and_expiry_in_order
    let creation_initial_limit = creation_standing(&Standing { ceiling: Some(false), owner_check: Some(Err(Unavailable)), ..browser });
    assert(creation_initial_limit == Err(Forbidden)); // checks creation_standing_rule as creation-initial-limit with creation_lookup_client::standing_rechecks_custody_and_expiry_in_order in creation_lookup::standing_rechecks_custody_and_expiry_in_order definition of account_access_rules::creation_standing
    let creation_owner_refusal = creation_standing(&Standing { owner_check: Some(Err(Unavailable)), standing: Some(Ok(true)), ..browser });
    assert(creation_owner_refusal == Err(Unavailable)); // checks creation_standing_rule as creation-owner-refusal with creation_lookup_client::standing_rechecks_custody_and_expiry_in_order in creation_lookup::standing_rechecks_custody_and_expiry_in_order definition of account_access_rules::creation_standing
    let creation_standing_failure = creation_standing(&Standing { standing: Some(Err(())), session: Some(Ok(None)), ..browser });
    assert(creation_standing_failure == Err(Unavailable)); // checks creation_standing_rule as creation-standing-failure with creation_lookup_client::standing_rechecks_custody_and_expiry_in_order in creation_lookup::standing_rechecks_custody_and_expiry_in_order definition of account_access_rules::creation_standing
    let creation_erasing = creation_standing(&Standing { standing: Some(Ok(true)), custody: Some(Err(())), ..browser });
    assert(creation_erasing == Err(Forbidden)); // checks creation_standing_rule as creation-erasing with creation_lookup_client::standing_rechecks_custody_and_expiry_in_order in creation_lookup::standing_rechecks_custody_and_expiry_in_order definition of account_access_rules::creation_standing
    let creation_session_read = creation_standing(&Standing { session: Some(Err(())), ..browser });
    assert(creation_session_read == Err(Unavailable)); // checks creation_standing_custody as creation-session-read with creation_lookup_client::standing_rechecks_custody_and_expiry_in_order in creation_lookup::standing_rechecks_custody_and_expiry_in_order definition of account_access_rules::creation_standing
    let creation_session_missing = creation_standing(&Standing { session: Some(Ok(None)), ..browser });
    assert(creation_session_missing == Err(Forbidden)); // checks creation_standing_custody as creation-session-missing with creation_lookup_client::standing_rechecks_custody_and_expiry_in_order in creation_lookup::standing_rechecks_custody_and_expiry_in_order definition of account_access_rules::creation_standing
    let creation_session_id = creation_standing(&Standing { session: Some(Ok(Some(SessionLogin { actual_id: different, ..session }))), ..browser });
    assert(creation_session_id == Err(Forbidden)); // checks creation_standing_custody as creation-session-id with creation_lookup_client::standing_rechecks_custody_and_expiry_in_order in creation_lookup::standing_rechecks_custody_and_expiry_in_order definition of account_access_rules::creation_standing
    let creation_session_subject = creation_standing(&Standing { session: Some(Ok(Some(SessionLogin { expected_subject: other, ..session }))), ..browser });
    assert(creation_session_subject == Err(Forbidden)); // checks creation_standing_custody as creation-session-subject with creation_lookup_client::standing_rechecks_custody_and_expiry_in_order in creation_lookup::standing_rechecks_custody_and_expiry_in_order definition of account_access_rules::creation_standing
    let creation_session_expiry = creation_standing(&Standing { session: Some(Ok(Some(SessionLogin { login: Login { subject, remaining: Some(0) }, ..session }))), ..browser });
    assert(creation_session_expiry == Err(Forbidden)); // checks creation_standing_custody as creation-session-expiry with creation_lookup_client::standing_rechecks_custody_and_expiry_in_order in creation_lookup::standing_rechecks_custody_and_expiry_in_order definition of account_access_rules::creation_standing
    let creation_session_owner = creation_standing(&Standing { session: Some(Ok(Some(SessionLogin { has_current_owner: false, ..session }))), ..browser });
    assert(creation_session_owner == Err(Unavailable)); // checks creation_standing_custody as creation-session-owner with creation_lookup_client::standing_rechecks_custody_and_expiry_in_order in creation_lookup::standing_rechecks_custody_and_expiry_in_order definition of account_access_rules::creation_standing
    let creation_session_custody = creation_standing(&Standing { custody: Some(Err(())), ..browser });
    assert(creation_session_custody == Err(Unavailable)); // checks creation_standing_custody as creation-session-custody with creation_lookup_client::standing_rechecks_custody_and_expiry_in_order in creation_lookup::standing_rechecks_custody_and_expiry_in_order definition of account_access_rules::creation_standing
    let creation_owner_custody = creation_standing(&Standing { custody: Some(Err(())), ..owner });
    assert(creation_owner_custody == Err(Unavailable)); // checks creation_standing_custody as creation-owner-custody with creation_lookup_client::standing_rechecks_custody_and_expiry_in_order in creation_lookup::standing_rechecks_custody_and_expiry_in_order definition of account_access_rules::creation_standing
    let creation_new_signin = creation_standing(&Standing { statement_owner: Some(Ok(Some(()))), ..statement });
    assert(creation_new_signin == Err(Unavailable)); // checks creation_standing_custody as creation-new-signin with creation_lookup_client::standing_rechecks_custody_and_expiry_in_order in creation_lookup::standing_rechecks_custody_and_expiry_in_order definition of account_access_rules::creation_standing
    let creation_statement_recheck = creation_standing(&Standing { statement_owner: Some(Err(())), ..statement });
    assert(creation_statement_recheck == Err(Unavailable)); // checks creation_standing_custody as creation-statement-recheck with creation_lookup_client::standing_rechecks_custody_and_expiry_in_order in creation_lookup::standing_rechecks_custody_and_expiry_in_order definition of account_access_rules::creation_standing
    let creation_final_expiry = creation_standing(&Standing { final_expiry: Some(Some(None)), ..browser });
    assert(creation_final_expiry == Err(Forbidden)); // checks creation_standing_rule as creation-final-expiry with creation_lookup_client::standing_rechecks_custody_and_expiry_in_order in creation_lookup::standing_rechecks_custody_and_expiry_in_order definition of account_access_rules::creation_standing
    let owner_first = creation_standing(&Standing { owner_check: None, ..browser });
    assert(owner_first == Ok(StandingAction::VerifyOwner));
    let standing_next = creation_standing(&Standing { standing: None, ..browser });
    assert(standing_next == Ok(StandingAction::ReadStanding));
    let session_next = creation_standing(&Standing { session: None, ..browser });
    assert(session_next == Ok(StandingAction::ReadSession));
    let browser_custody = creation_standing(&Standing { custody: None, ..browser });
    assert(browser_custody == Ok(StandingAction::CheckSessionCustody));
    let owner_custody = creation_standing(&Standing { custody: None, ..owner });
    assert(owner_custody == Ok(StandingAction::CheckOwnerCustody));
    let statement_recheck = creation_standing(&Standing { statement_owner: None, ..statement });
    assert(statement_recheck == Ok(StandingAction::RecheckStatement));
    let check_clock = creation_standing(&Standing { final_expiry: None, ..browser });
    assert(check_clock == Ok(StandingAction::CheckExpiry));
    let live_browser = creation_standing(&browser);
    assert(live_browser == Ok(StandingAction::Ready));
    let live_owner = creation_standing(&Standing { initial: None, final_expiry: Some(None), ..owner });
    assert(live_owner == Ok(StandingAction::Ready));
    let live_statement = creation_standing(&statement);
    assert(live_statement == Ok(StandingAction::Ready));
}

}
