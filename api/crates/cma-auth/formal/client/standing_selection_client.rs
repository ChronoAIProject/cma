use cma_types::resource_access::CredentialSource;
verus! {

pub fn check_opening_standing_check() {
    let deferred = opening_standing_check(true, true, "GET", Some("/api/v1/sandboxes"));
    let inventory = opening_standing_check(false, true, "GET", Some("/api/v1/sandboxes"));
    let command = opening_standing_check(true, false, "POST", Some("/api/v1/agents/{id}/input"));
    let head = opening_standing_check(false, false, "HEAD", Some("/api/v1/sandboxes"));
    let absent = opening_standing_check(false, false, "GET", None);
    assert(deferred is CachedDenial && inventory is OpeningRead && command is OpeningRead && head is AccountGate && absent is AccountGate); // checks opening_standing_check_rule with check_opening_standing_check in standing_selection::opening_checks_preserve_precedence_and_exact_routes
}

pub fn check_account_standing_verdict() {
    let active = account_standing_verdict(Some(false));
    let erasing = account_standing_verdict(Some(true));
    let unknown = account_standing_verdict(None);
    assert(active is Allow && erasing is Erasing && unknown is Unavailable); // checks account_standing_verdict_rule with check_account_standing_verdict in standing_selection::unchecked_standing_is_unavailable
}

pub fn check_opening_standing_verdict() {
    let active = opening_standing_verdict(&Ok::<Option<u64>, u64>(Some(7)));
    let erasing = opening_standing_verdict(&Ok::<Option<u64>, u64>(None));
    let unknown = opening_standing_verdict(&Err::<Option<u64>, u64>(5));
    assert(active is Allow && erasing is Erasing && unknown is Unavailable); // checks opening_standing_verdict_rule with check_opening_standing_verdict in standing_selection::opening_evidence_preserves_each_read_result
}

pub fn check_sole_post_auth_key() {
    let good = [b'a', b'!'];
    let bad = [b'a', b' '];
    let good = good.as_slice();
    let bad = bad.as_slice();
    proof {
        assert(good@ =~= seq![b'a', b'!']);
        assert(bad@ =~= seq![b'a', b' ']);
        assert forall |i: int| 0 <= i < good@.len() implies
            0x21 <= #[trigger] good@[i] <= 0x7e by {
            assert(i == 0 || i == 1);
        }
        assert(!(0x21 <= bad@[1] <= 0x7e));
        assert(!cma_types::operation::visible_key(bad));
    }
    let exact = sole_post_auth_key(Some(good), false);
    let duplicate = sole_post_auth_key(Some(good), true);
    let invalid = sole_post_auth_key(Some(bad), false);
    let missing = sole_post_auth_key(None, false);
    assert(exact is Some && exact->Some_0@ == seq![b'a', b'!'] && duplicate is None && invalid is None && missing is None); // checks sole_post_auth_key_rule with check_sole_post_auth_key in standing_selection::sole_post_auth_key_preserves_the_exact_bytes
}


pub fn check_relay_entry(peer: &u64) {
    let retained: CredentialSource<u64> = CredentialSource::Retained;
    let request_bound = CredentialSource::RequestBoundRead { expires_at: 8u64 };
    let conflict = relay_entry(&retained, Some(peer), true, true);
    let peer_first = relay_entry(&request_bound, Some(peer), false, true);
    let bound = relay_entry(&request_bound, None::<&u64>, false, true);
    let custody = relay_entry(&retained, None::<&u64>, true, true);
    let fresh = relay_entry(&retained, None::<&u64>, true, false);
    assert(conflict is Refuse && (peer_first matches RelayEntry::RecheckPeer(original) && original == peer) && bound is RequestBound && custody is RetainedProvider && fresh is ResolveFresh); // checks relay_entry_rule with check_relay_entry in standing_selection::relay_dispatch_keeps_peer_and_request_bound_precedence
}


pub fn check_relay_authority() {
    use cma_types::Capability;
    let observed = &[Capability::UseOwnSandboxes, Capability::ManageOwnBots];
    let expected = &[Capability::UseOwnSandboxes];
    let exact = relay_authority_matches("subject", "subject", Some(expected), expected);
    let inactive = relay_authority_matches("subject", "subject", None, expected);
    let extra = relay_authority_matches("subject", "subject", Some(observed), expected);
    let other = relay_authority_matches("other", "subject", Some(expected), expected);
    proof {
        reveal_strlit("subject");
        reveal_strlit("other");
    }
    assert(exact && !inactive && !extra && !other); // checks relay_authority_rule with check_relay_authority in standing_selection::relay_authority_requires_the_exact_live_subject_and_grants
}


pub fn check_relay_peer_authority() {
    use cma_types::Capability;
    let observed = &[Capability::UseOwnSandboxes];
    let retained = CredentialSource::<u64>::Retained;
    let bound = CredentialSource::<u64>::Binding;
    let exact = relay_peer_authority_matches(&retained, "subject", "subject", observed, observed);
    let wrong_source = relay_peer_authority_matches(&bound, "subject", "subject", observed, observed);
    let wrong_scope = relay_peer_authority_matches(&retained, "subject", "subject", observed, &[]);
    let wrong_subject = relay_peer_authority_matches(&retained, "other", "subject", observed, observed);
    proof {
        reveal_strlit("subject");
        reveal_strlit("other");
    }
    assert(exact && !wrong_source && !wrong_scope && !wrong_subject); // checks relay_peer_authority_rule with check_relay_peer_authority in standing_selection::peer_authority_requires_retained_source_and_the_exact_caller
}


pub fn check_relay_read() {
    let current = relay_read(Ok::<Option<u64>, u64>(Some(3)));
    let missing = relay_read(Ok::<Option<u64>, u64>(None));
    let unavailable = relay_read(Err::<Option<u64>, u64>(7));
    assert((current matches RelayRead::Current(value) && value == 3) && missing is Missing && (unavailable matches RelayRead::Unavailable(error) && error == 7)); // checks relay_read_rule with check_relay_read in standing_selection::relay_store_read_keeps_presence_absence_and_the_original_error
}


pub fn check_relay_recheck(peer: &u64, browser: &u64, evidence: &u64) {
    let with_peer = relay_recheck_plan(Some(peer), Some(browser), Some(evidence));
    let local = relay_recheck_plan(None::<&u64>, Some(browser), Some(evidence));
    let empty = relay_recheck_plan(None::<&u64>, None::<&u64>, None::<&u64>);
    assert((with_peer matches RelayRecheck::Peer(original) && original == peer) && (local matches RelayRecheck::Local { browser: retained, verification: original } && retained == Some(browser) && original == Some(evidence)) && (empty matches RelayRecheck::Local { browser: None, verification: None })); // checks relay_recheck_plan_rule with check_relay_recheck in standing_selection::relay_recheck_keeps_the_original_observations
}


pub fn check_relay_custody_refusal() {
    let changed = relay_custody_refusal(RelayCustodyFailure::Changed);
    let publication = relay_custody_refusal(RelayCustodyFailure::PublicationChanged);
    let consumption = relay_custody_refusal(RelayCustodyFailure::ConsumptionChanged);
    let store = relay_custody_refusal(RelayCustodyFailure::StoreUnavailable);
    assert(changed is Unauthorized && publication is Unavailable && consumption is Unavailable && store is Unavailable); // checks relay_custody_refusal_rule with check_relay_custody_refusal in standing_selection::relay_distinguishes_a_confirmed_custody_change
}

pub fn check_retained_request_receipt(
    source: &CredentialSource<u64>, credential: Option<&str>, receipts: &[u64],
) {
    let selected = retained_request_receipt(source, credential, receipts);
    let retained = CredentialSource::<u64>::Retained;
    let independent = CredentialSource::<u64>::Independent { expires_at: None };
    let original: &[u64] = &[17];
    let ambiguous: &[u64] = &[17, 19];
    let admitted = retained_request_receipt(&retained, Some("credential"), original);
    let none = retained_request_receipt(&retained, None, original);
    let wrong_source = retained_request_receipt(&independent, Some("credential"), original);
    let multiple = retained_request_receipt(&retained, Some("credential"), ambiguous);
    assert((selected.is_some() <==> source is Retained && credential is Some && receipts@.len() == 1) && (selected matches Some(value) ==> *value == receipts@[0]) && (admitted matches Some(value) && *value == 17) && none is None && wrong_source is None && multiple is None); // checks retained_request_receipt_rule with check_retained_request_receipt in standing_selection::retained_request_receipt_requires_unambiguous_custody
}

pub fn check_request_evidence_needed(
    browser: Option<&u64>, bearer: Option<&u64>, retained: Option<&u64>,
    opening: Option<&u64>, deferred: Option<&u64>, receipt: &u64,
) {
    let needed = request_evidence_needed(browser, bearer, retained, opening, deferred);
    let empty = request_evidence_needed::<u64, u64, u64, u64, u64>(None, None, None, None, None);
    let pending = request_evidence_needed::<u64, u64, u64, u64, u64>(
        None, None, None, None, Some(receipt),
    );
    assert(((browser is Some || bearer is Some || retained is Some || opening is Some || deferred is Some) <==> needed) && !empty && pending); // checks request_evidence_needed_rule with check_request_evidence_needed in standing_selection::request_evidence_keeps_any_original_receipt_or_standing_check
}

pub fn check_browser_successor(
    previous_subject: &str, subject: &str, previous_incarnation: &str, incarnation: &str,
    previous: u64, current: u64,
) {
    let allowed = browser_successor_allowed(
        previous_subject, subject, previous_incarnation, incarnation, previous, current,
    );
    let successor = browser_successor_allowed("a", "a", "old", "old", 13, 14);
    let same = browser_successor_allowed("a", "a", "old", "old", 13, 13);
    let other_owner = browser_successor_allowed("a", "b", "old", "old", 13, 14);
    let other_record = browser_successor_allowed("a", "a", "old", "new", 13, 14);
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("old");
        reveal_strlit("new");
    }
    assert((allowed <==> current > previous && previous_subject@ =~= subject@ && previous_incarnation@ =~= incarnation@) && successor && !same && !other_owner && !other_record); // checks browser_successor_rule with check_browser_successor in standing_selection::browser_successor_keeps_the_original_custody_fence
}

pub fn check_browser_usable_token(token: &str, remaining: Option<u128>) {
    let actual = browser_token_is_usable(token, remaining);
    let valid = browser_token_is_usable("x", Some(1));
    let blank = browser_token_is_usable("", Some(1));
    let deadline = browser_token_is_usable("x", Some(0));
    let elapsed = browser_token_is_usable("x", None);
    proof {
        reveal_strlit("x");
        reveal_strlit("");
        assert("x"@.len() == 1 && "x"@[0] == 'x');
        assert(!'x'.is_whitespace());
        assert(cma_types::resource_access::has_non_whitespace("x"@));
        assert(""@.len() == 0);
    }
    assert((actual ==> (remaining matches Some(nanos) && nanos >= 1)) && valid && !blank && !deadline && !elapsed); // checks browser_usable_token_rule with check_browser_usable_token in standing_selection::browser_tokens_require_nonblank_text_and_strict_expiry
}

pub fn check_browser_login_start(remaining: Option<u128>, read_only: bool) {
    let action = browser_login_start(remaining, read_only);
    let readonly_expiry = browser_login_start(Some(0), true);
    let writable_expiry = browser_login_start(None, false);
    let readonly_live = browser_login_start(Some(1), true);
    let writable_live = browser_login_start(Some(1), false);
    assert((action is DeleteExpiredLogin ==> !read_only && (remaining is None || remaining == Some(0))) && readonly_expiry is Refuse && writable_expiry is DeleteExpiredLogin && readonly_live is ReadSubject && writable_live is ReadSubject); // checks browser_login_start_rule with check_browser_login_start in standing_selection::expired_browser_login_cleanup_requires_a_writable_request
}

pub fn check_browser_custody_token(
    subject: &str, incarnation: &str, generation: u64, token: &str, expiry: u64,
) {
    let actual = browser_custody_token(
        (subject, incarnation, generation), (subject, incarnation, generation),
        token, Some((token, expiry)),
    );
    let original = ("s", "i", 8);
    let wrong_owner = browser_custody_token(original, ("o", "i", 8), "a", Some(("a", 23u64)));
    let wrong_record = browser_custody_token(original, ("s", "j", 8), "a", Some(("a", 23u64)));
    let rotated = browser_custody_token(original, ("s", "i", 9), "a", Some(("a", 23u64)));
    let older = browser_custody_token(original, ("s", "i", 7), "a", Some(("a", 23u64)));
    let wrong_token = browser_custody_token(original, original, "a", Some(("b", 23u64)));
    let exact = browser_custody_token(original, original, "a", Some(("a", 23u64)));
    proof {
        reveal_strlit("s");
        reveal_strlit("o");
        reveal_strlit("i");
        reveal_strlit("j");
        reveal_strlit("a");
        reveal_strlit("b");
    }
    assert(actual == Some(expiry) && exact == Some(23) && wrong_owner is None && wrong_record is None && rotated is None && older is None && wrong_token is None); // checks browser_custody_token_rule with check_browser_custody_token in standing_selection::browser_custody_requires_the_original_token_and_fence
}

pub fn check_browser_custody_expiry(original: Option<u128>, observed: Option<u128>, exact: bool) {
    let actual = browser_custody_expiry(original, observed, exact);
    let exact_live = browser_custody_expiry(Some(19), Some(19), true);
    let different = browser_custody_expiry(Some(19), Some(20), true);
    let ordinary = browser_custody_expiry(Some(19), Some(20), false);
    let deadline = browser_custody_expiry(Some(0), Some(0), true);
    let expired = browser_custody_expiry(None, None, false);
    assert((actual && exact ==> original == observed) && exact_live && !different && ordinary && !deadline && !expired); // checks browser_custody_expiry_rule with check_browser_custody_expiry in standing_selection::browser_custody_expiry_is_live_and_exact_when_requested
}

pub fn check_browser_final_read(proposal: Option<&u64>, receipt: Option<&u64>) {
    let joined = browser_final_read(proposal, receipt);
    let value = 7u64;
    let missing = browser_final_read(None::<&u64>, Some(&value));
    let verified = browser_final_read(Some(&value), Some(&value));
    let lookup_only = browser_final_read(Some(&value), None::<&u64>);
    assert((!joined <==> proposal is Some && receipt is None) && missing && verified && !lookup_only); // checks browser_final_read_rule with check_browser_final_read in standing_selection::browser_final_read_preserves_the_joined_custody_gate
}

pub fn check_browser_relay_slot(slot: Option<u64>, credential: Option<&str>) {
    let selected = browser_relay_slot(slot, credential);
    let ready = browser_relay_slot(Some(7u64), Some("token"));
    let hidden = browser_relay_slot(Some(7u64), None);
    let unrequested = browser_relay_slot(None::<u64>, Some("token"));
    assert((selected matches Some(value) ==> slot == Some(value) && credential is Some) && ready == Some(7) && hidden is None && unrequested is None); // checks browser_relay_slot_rule with check_browser_relay_slot in standing_selection::browser_relay_publication_requires_the_original_slot_and_credential
}

pub fn check_browser_retry_path(cause: BrowserRetryCause, custody: Option<Result<(), u64>>) {
    let actual = browser_retry_path(cause, custody);
    let unchanged = browser_retry_path(BrowserRetryCause::Consumption, Some(Ok::<(), u64>(())));
    let changed = browser_retry_path(BrowserRetryCause::Consumption, Some(Err::<(), u64>(7)));
    let missing = browser_retry_path(BrowserRetryCause::Rotation, None::<Result<(), u64>>);
    let published = browser_retry_path(BrowserRetryCause::Publication, Some(Ok::<(), u64>(())));
    let replaced = browser_retry_path(BrowserRetryCause::Publication, Some(Err::<(), u64>(7)));
    assert((cause is Consumption && (custody matches Some(Ok(()))) ==> actual is RefuseUnchangedConsumption) && unchanged is RefuseUnchangedConsumption && changed is Successor && missing is Successor && (published matches BrowserRetryPath::Publication { unchanged: true }) && (replaced matches BrowserRetryPath::Publication { unchanged: false })); // checks browser_retry_path_rule with check_browser_retry_path in standing_selection::browser_retry_refuses_unchanged_consumption_and_keeps_publication_evidence
}

pub fn check_browser_retry_completion(observed: Result<Option<u64>, u64>, remaining: Option<u128>) {
    let actual = browser_retry_completion(observed, remaining);
    let recovered = browser_retry_completion(Ok::<_, u64>(Some(8)), Some(1));
    let deadline = browser_retry_completion(Ok::<_, u64>(Some(8)), Some(0));
    let missing = browser_retry_completion(Ok::<Option<u64>, u64>(None), Some(1));
    let failure = browser_retry_completion(Err::<Option<u64>, _>(7), None);
    assert((actual matches BrowserRetryCompletion::Recovered(value) ==> observed == Ok(Some(value)) && remaining.is_some() && remaining != Some(0)) && (recovered matches BrowserRetryCompletion::Recovered(value) && value == 8) && deadline is RequireSignIn && missing is RequireSignIn && (failure matches BrowserRetryCompletion::StoreError(error) && error == 7)); // checks browser_retry_completion_rule with check_browser_retry_completion in standing_selection::browser_retry_retains_live_result_or_original_store_error
}

pub fn check_browser_verification_plan() {
    use BrowserVerificationError::{Retry, Store};
    let success = browser_verification_plan(Ok::<_, BrowserVerificationError<u64>>(8));
    let failure = browser_verification_plan(Err::<u64, _>(Store(7)));
    let rotation = browser_verification_plan(Err::<u64, BrowserVerificationError<u64>>(Retry(BrowserRetryCause::Rotation)));
    let publication = browser_verification_plan(Err::<u64, BrowserVerificationError<u64>>(Retry(BrowserRetryCause::Publication)));
    let consumption = browser_verification_plan(Err::<u64, BrowserVerificationError<u64>>(Retry(BrowserRetryCause::Consumption)));
    proof {
        reveal_strlit("cma_browser_cookie_rotation_total");
        reveal_strlit("cma_browser_cookie_publication_recovery_total");
    }
    assert((success matches BrowserVerificationPlan::Verified(value) && value == 8) && (failure matches BrowserVerificationPlan::StoreError(error) && error == 7) && (rotation matches BrowserVerificationPlan::Retry { cause, counter } && cause is Rotation && counter@ == "cma_browser_cookie_rotation_total"@) && (publication matches BrowserVerificationPlan::Retry { cause, counter } && cause is Publication && counter@ == "cma_browser_cookie_publication_recovery_total"@) && (consumption matches BrowserVerificationPlan::Retry { cause, counter } && cause is Consumption && counter@ == "cma_browser_cookie_publication_recovery_total"@)); // checks browser_verification_plan_rule with check_browser_verification_plan in standing_selection::browser_verification_preserves_the_result_and_retry_cause
}

pub fn check_browser_point_login(login: Option<u64>) {
    let current = browser_point_login::<_, u64>(login);
    let present = browser_point_login::<_, u64>(Some(17));
    let absent = browser_point_login::<u64, u64>(None);
    assert((current matches Some((observed, subject)) ==> login == Some(observed) && subject is None) && present == Some((17, None)) && absent is None); // checks browser_point_login_rule with check_browser_point_login in standing_selection::browser_point_login_keeps_only_the_original_login
}

pub fn check_browser_subject_read(enabled: bool, subject: u64, joined: Option<u64>) {
    let current = browser_subject_read(enabled, subject, joined);
    let point = browser_subject_read(false, 7, Some(19));
    let found = browser_subject_read(true, 7, Some(19));
    let absent = browser_subject_read::<_, u64>(true, 7, None);
    assert((current matches BrowserSubjectRead::Lookup(address) ==> !enabled && address == subject) && (point matches BrowserSubjectRead::Lookup(address) && address == 7) && (found matches BrowserSubjectRead::UseJoined(value) && value == Some(19)) && (absent matches BrowserSubjectRead::UseJoined(value) && value is None)); // checks browser_subject_read_rule with check_browser_subject_read in standing_selection::browser_subject_selection_retains_joined_absence_and_point_address
}

pub fn check_browser_retry_receipt(observed: Option<(u64, Option<u64>)>) {
    let selected = browser_retry_receipt(observed);
    let with_receipt = browser_retry_receipt(Some((7, Some(17))));
    let missing = browser_retry_receipt::<_, u64>(Some((7, None)));
    let absent = browser_retry_receipt::<u64, u64>(None);
    assert((selected.is_some() ==> selected == observed && (selected matches Some((_, Some(_))))) && with_receipt == Some((7, Some(17))) && missing is None && absent is None); // checks browser_retry_receipt_rule with check_browser_retry_receipt in standing_selection::browser_retry_releases_only_the_original_receipt
}

pub fn check_browser_login_read(joined: bool, address: u64) {
    let read = browser_login_read(joined, address);
    let together = browser_login_read(true, 17u64);
    let point = browser_login_read(false, 23u64);
    assert((read matches BrowserLoginRead::Joined(id) ==> joined && id == address) && (read matches BrowserLoginRead::Point(id) ==> !joined && id == address) && (together matches BrowserLoginRead::Joined(id) && id == 17) && (point matches BrowserLoginRead::Point(id) && id == 23)); // checks browser_login_read_rule with check_browser_login_read in standing_selection::browser_login_reader_uses_its_configured_path_and_original_address
}

pub fn check_browser_refresh_plan(login: &str, stored: &str, read_only: bool) {
    let actual = browser_refresh_plan(login, stored, read_only);
    let joined = browser_refresh_plan("owner", "owner", false);
    let lookup = browser_refresh_plan("owner", "owner", true);
    let crossed = browser_refresh_plan("owner", "other", false);
    let crossed_lookup = browser_refresh_plan("owner", "other", true);
    proof {
        reveal_strlit("owner");
        reveal_strlit("other");
    }
    assert(((actual is RefreshThenVerify) <==> login@ =~= stored@ && !read_only) && joined is RefreshThenVerify && lookup is VerifyCurrent && crossed is RejectSubject && crossed_lookup is RejectSubject); // checks browser_refresh_plan_rule with check_browser_refresh_plan in standing_selection::browser_refresh_checks_subject_before_planning_writes
}

pub fn check_browser_session_release(verified: Option<(u64, Option<u64>)>) {
    let actual = browser_session_release(verified);
    let both = browser_session_release(Some((17, Some(19))));
    let request = browser_session_release::<_, u64>(Some((17, None)));
    let refuse = browser_session_release::<u64, u64>(None);
    assert((actual matches BrowserSessionRelease::WithReceipt { request, receipt } ==> verified == Some((request, Some(receipt)))) && (both matches BrowserSessionRelease::WithReceipt { request, receipt } && request == 17 && receipt == 19) && (request matches BrowserSessionRelease::Request(value) && value == 17) && refuse is Refuse); // checks browser_session_release_rule with check_browser_session_release in standing_selection::browser_session_releases_the_original_request_and_receipt
}

pub fn check_browser_retained_caller(subject: cma_types::SubjectId) {
    let ghost original = subject;
    let active = browser_retained_caller(Some(subject));
    let gone = browser_retained_caller(None);
    assert((active matches Some(caller) && caller.subject == original && cma_types::authz::granted_set(&caller.authorization) =~= Set::<cma_types::Capability>::empty()) && gone is None); // checks browser_retained_caller_rule with check_browser_retained_caller in standing_selection::browser_login_without_a_subject_grants_nothing
}

pub fn check_post_auth_read(standing: Result<u64, u64>, audit: Result<(), u64>, custody: u64) {
    use PostAuthReadRefusal::*;

    let actual = complete_post_auth_read(standing, audit, custody);
    let both_failed = complete_post_auth_read::<u64, _, _, _>(Err(23u64), Err(7u64), 41u64);
    let audit_failed = complete_post_auth_read::<_, _, u64, _>(Ok(17u64), Err(7u64), 41u64);
    let accepted = complete_post_auth_read::<_, _, u64, u64>(Ok(17u64), Ok(()), 41u64);
    assert((actual matches Ok((opening, retained)) ==> standing == Ok(opening) && audit is Ok && retained == custody) && (actual matches Err(Standing(error)) ==> standing == Err(error)) && both_failed == Err(Standing(23)) && audit_failed == Err(AuditUnavailable) && accepted == Ok((17, 41))); // checks post_auth_read_rule with check_post_auth_read in standing_selection::post_auth_read_keeps_standing_refusal_priority_and_exact_evidence
}

pub fn check_post_auth_schedule(command: &DirectCommandDeferral, can_delete: bool, authority: bool, key: bool) {
    use PostAuthReadSchedule::*;

    let observed = post_auth_read_schedule(command, can_delete, authority, key);
    let base = DirectCommandDeferral {
        enabled: true, method: "POST", route: Some("/api/v1/agents/{id}/input"),
        unbound: true, can_use_sandboxes: true, independent: true,
    };
    let response = DirectCommandDeferral { route: Some("/api/v2/responses"), ..base };
    let bound = DirectCommandDeferral { unbound: false, ..response };
    let deletion = DirectCommandDeferral {
        method: "DELETE", route: Some("/api/v1/sandboxes/{id}"), ..base
    };
    let spoofed = DirectCommandDeferral { route: Some("/api/v1/agents/actual/input"), ..base };
    let direct = post_auth_read_schedule(&base, true, true, true);
    let opening = post_auth_read_schedule(&base, true, true, false);
    let submission = post_auth_read_schedule(&response, true, true, true);
    let bound = post_auth_read_schedule(&bound, true, true, true);
    let sandbox = post_auth_read_schedule(&deletion, true, true, true);
    let spoofed = post_auth_read_schedule(&spoofed, true, true, true);
    assert((observed is DirectCommand ==> command.enabled && command.unbound && command.independent && command.can_use_sandboxes && authority && key) && direct is DirectCommand && opening is AgentCommand && submission is ResponseSubmission && bound is Concurrent && sandbox is SandboxDeletion && spoofed is Concurrent); // checks post_auth_schedule_rule with check_post_auth_schedule in standing_selection::post_auth_schedule_uses_the_exact_route_and_authority
}

pub fn check_personal_inventory_route(method: &str, path: &str) {
    use PersonalInventoryRoute::*;

    let actual = personal_inventory_route(method, path);
    let agents = personal_inventory_route("GET", "/api/v1/agents");
    let sandboxes = personal_inventory_route("GET", "/api/v1/sandboxes");
    let head = personal_inventory_route("HEAD", "/api/v1/sandboxes");
    let item = personal_inventory_route("GET", "/api/v1/agents/actual");
    assert((actual is Some ==> method@ == "GET"@) && agents == Some(Agents) && sandboxes == Some(Sandboxes) && head is None && item is None); // checks personal_inventory_route_rule with check_personal_inventory_route in standing_selection::personal_inventory_uses_the_exact_get_collection
}

pub fn check_personal_inventory_query(route: PersonalInventoryRoute, key: &str, value: &str) {
    use PersonalInventoryRoute::*;

    let actual = personal_inventory_query_allows(route, key, value);
    let organization = personal_inventory_query_allows(Agents, "organization", "");
    let shared = personal_inventory_query_allows(Sandboxes, "shared", "true");
    let unshared = personal_inventory_query_allows(Sandboxes, "shared", "false");
    let wrong_case = personal_inventory_query_allows(Sandboxes, "shared", "False");
    let agent_shared = personal_inventory_query_allows(Agents, "shared", "true");
    assert((actual ==> key@ != "organization"@ && (route is Sandboxes && key@ == "shared"@ ==> value@ == "false"@)) && !organization && !shared && unshared && !wrong_case && agent_shared); // checks personal_inventory_query_rule with check_personal_inventory_query in standing_selection::personal_inventory_applies_each_decoded_query_pair
}

pub fn check_post_auth_inventory_template(method: &str, route: Option<&str>) {
    let actual = post_auth_inventory_template(method, route);
    let list = post_auth_inventory_template("GET", Some("/api/v1/sandboxes"));
    let head = post_auth_inventory_template("HEAD", Some("/api/v1/sandboxes"));
    let single = post_auth_inventory_template("GET", Some("/api/v1/sandboxes/{id}"));
    let unmatched = post_auth_inventory_template("GET", None);
    assert((actual ==> method@ == "GET"@) && list && !head && !single && !unmatched); // checks post_auth_inventory_template_rule with check_post_auth_inventory_template in standing_selection::post_auth_inventory_requires_the_exact_get_template
}

pub fn check_post_auth_audit_route(source: &CredentialSource<u64>) {
    let active_proxy = post_auth_audit_route(true, true, false, source);
    let no_scope = post_auth_audit_route(false, true, true, source);
    let retained = post_auth_audit_route(true, false, true, &CredentialSource::<u64>::Retained);
    let binding = post_auth_audit_route(true, false, true, &CredentialSource::<u64>::Binding);
    let independent = post_auth_audit_route(true, false, true, &CredentialSource::Independent { expires_at: Some(4u64) });
    let non_provider = post_auth_audit_route(true, false, false, &CredentialSource::<u64>::Retained);
    assert(active_proxy is Proxy && no_scope is Inactive && retained is Browser && binding is Binding && independent is Independent && non_provider is Other); // checks post_auth_audit_route_rule with check_post_auth_audit_route in standing_selection::post_auth_audit_requires_scope_and_keeps_proxy_precedence
}

pub fn check_post_auth_audit_attribution(token: &str) {
    use vstd::string::StringSliceAdditionalSpecFns;

    let key = post_auth_audit_attribution(PostAuthAuditRoute::Independent, Some(token));
    let bearer = post_auth_audit_attribution(PostAuthAuditRoute::Independent, None);
    let proxy = post_auth_audit_attribution(PostAuthAuditRoute::Proxy, Some(token));
    let browser = post_auth_audit_attribution(PostAuthAuditRoute::Browser, None);
    let binding = post_auth_audit_attribution(PostAuthAuditRoute::Binding, None);
    let other = post_auth_audit_attribution(PostAuthAuditRoute::Other, None);
    let absent = post_auth_audit_attribution(PostAuthAuditRoute::Inactive, None);
    assert((key matches Some(a) && a.channel is Api && ((a.credential is AgentKey) == cma_auth::rules::agent_key_prefix_rule(token.spec_bytes())) && a.scope@ == "personal"@) && (bearer matches Some(a) && a.credential is DirectBearer) && (proxy matches Some(a) && a.credential is IdentityProxy && a.scope@ == "proxy"@) && (browser matches Some(a) && a.channel is Web && a.credential is WebSession) && (binding matches Some(a) && a.channel is Service && a.credential is BindingKey) && (other matches Some(a) && a.channel is Unknown && a.credential is Other) && absent is None); // checks post_auth_audit_attribution_rule with check_post_auth_audit_attribution in standing_selection::post_auth_audit_projects_exact_attribution
}

pub fn check_deferred_post_auth<E>(task: u64, audit: Result<(), E>) {
    let succeeded = deferred_post_auth_action(Some(task), Ok::<(), u64>(()));
    let no_task = deferred_post_auth_action(None::<u64>, Ok::<(), u64>(()));
    let no_task_failed = deferred_post_auth_action(None::<u64>, Err(3u64));
    let failed = deferred_post_auth_action(Some(task), Err(3u64));
    let observed = deferred_post_auth_action(Some(task), audit);
    assert((succeeded matches DeferredPostAuthAction::ReturnEvidence(value) && value == Some(task)) && (no_task matches DeferredPostAuthAction::ReturnEvidence(value) && value is None) && no_task_failed is CheckStanding && (failed matches DeferredPostAuthAction::ResolveOpening(value) && value == task) && (audit is Err ==> observed is ResolveOpening)); // checks deferred_post_auth_rule with check_deferred_post_auth in standing_selection::deferred_post_auth_keeps_the_exact_opening_task
}

pub fn check_account_deletion_cache_header(method: &str, path: &str) {
    let actual = account_deletion_cache_header(method, path);
    let get = account_deletion_cache_header("GET", "/api/v1/account/deletion");
    let post = account_deletion_cache_header("POST", "/api/v1/account/deletion");
    let head = account_deletion_cache_header("HEAD", "/api/v1/account/deletion");
    let other = account_deletion_cache_header("GET", "/api/v1/account/deletion/extra");
    assert((actual matches Some(header) ==> header@ == "private, no-store"@) && (get matches Some(value) && value@ == "private, no-store"@) && post is Some && head is None && other is None); // checks account_deletion_cache_header_rule with check_account_deletion_cache_header in standing_selection::account_cache_header_has_the_exact_path_method_and_value
}

pub fn check_peer_preview_refusal(status: u16) {
    let actual = peer_preview_uses_store_failure(status);
    let unavailable = peer_preview_uses_store_failure(503);
    let unauthorized = peer_preview_uses_store_failure(401);
    let timeout = peer_preview_uses_store_failure(504);
    assert((actual <==> status == 503) && unavailable && !unauthorized && !timeout); // checks peer_preview_refusal_rule with check_peer_preview_refusal in standing_selection::peer_preview_maps_only_service_unavailable
}

pub fn check_peer_preview_release(observed: Option<(u64, bool)>) {
    let actual = peer_preview_release(observed);
    let live = peer_preview_release(Some((17u64, true)));
    let expired = peer_preview_release(Some((17u64, false)));
    let timeout = peer_preview_release::<u64>(None);
    assert((actual matches Some(response) ==> observed == Some((response, true))) && live == Some(17u64) && expired is None && timeout is None); // checks peer_preview_release_rule with check_peer_preview_release in standing_selection::peer_preview_keeps_the_exact_live_response
}

}
