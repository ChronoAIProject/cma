use vstd::string::StringSliceAdditionalSpecFns;
use crate::rules::{agent_key_prefix_rule, browser_expiry_rule};

verus! {

pub open spec fn account_key_identity_rule<T>(
    independent_expiry: Option<Option<T>>,
    bound: bool,
    id: Option<&str>,
    digest: bool,
    result: Option<(&str, Option<T>)>,
) -> bool {
    let eligible = independent_expiry is Some && !bound && digest && id is Some;
    match result {
        None => !eligible,
        Some((key, expiry)) => eligible && id == Some(key) && independent_expiry == Some(expiry),
    }
}

pub open spec fn account_read_route_rule(method: &str, path: &str, proxy: bool, key: bool, export: bool, result: AccountReadRoute) -> bool {
    let direct_get = method@ == "GET"@ && !proxy && key;
    let session = path@ == "/auth/session"@;
    let account = path@ == "/api/v1/account/quota"@ || path@ == "/api/v1/account/legal-consent"@ || path@ == "/api/v1/account/deletion"@;
    let export_route = path@ == "/api/v1/account/privacy-export"@ || path@ == "/api/v1/account/privacy-export/agents/{id}/transcript"@;
    let audited = account || (export && export_route);
    &&& result is Session ==> direct_get && session
    &&& result is Audit ==> direct_get && audited
    &&& result is Refuse ==> !direct_get || !(session || audited)
}

pub open spec fn deletion_read_access_rule(owner: bool, read: bool, method: &str, path: &str, result: bool) -> bool {
    let key_status_read = read && method@ == "GET"@ && path@ == "/api/v1/account/deletion"@;
    &&& result ==> owner || key_status_read
    &&& owner || key_status_read ==> result
}

pub open spec fn bot_key_route_rule(method: &str, route: &str, manage: bool, result: BotKeyRoute) -> bool {
    let collection = route@ == "/api/v1/bots"@;
    let detail = route@ == "/api/v1/bots/{bot_id}"@;
    let local = (method@ == "GET"@ || method@ == "HEAD"@) && (collection || detail);
    let create = method@ == "POST"@ && collection;
    &&& result is Refuse ==> !manage
    &&& result is ReadLocally ==> manage && local
    &&& result is AttachLogin ==> manage && create
    &&& result is VerifyLogin ==> manage && !(create || local)
}

pub open spec fn lookup_subject_rule(expected: &SubjectId, observed: &SubjectId, result: bool) -> bool {
    result == (expected.0@ =~= observed.0@)
}

pub open spec fn lookup_authority_rule(person: bool, stored: Option<bool>, result: LookupAuthority) -> bool {
    &&& result is StoredOwner <==> stored == Some(true)
    &&& result is Statement <==> person && stored is None
}

pub open spec fn creation_key_readback_rule(owner: &SubjectId, observed_owner: &SubjectId, id: &str, observed_id: Option<&str>, sandbox: bool, result: bool) -> bool {
    let same_owner = owner.0@ =~= observed_owner.0@;
    let same_key = match observed_id { Some(observed) => observed@ == id@, None => false };
    &&& result ==> same_owner && same_key && sandbox
    &&& same_owner && same_key && sandbox ==> result
}

pub open spec fn privacy_export_visible_rule(caller: &SubjectId, owner: Option<&SubjectId>, reader: Option<&SubjectId>, erasing: bool, enabled: bool, sandbox: bool, result: bool) -> bool {
    let owner_match = match owner { Some(owner) => owner.0@ =~= caller.0@, None => false };
    let reader_match = match reader { Some(reader) => reader.0@ =~= caller.0@, None => false };
    &&& result ==> !erasing && enabled && sandbox && (owner_match || reader_match)
    &&& !erasing && enabled && sandbox && (owner_match || reader_match) ==> result
}

pub open spec fn subscription_audit_rule(person: bool, signed: bool, id: Option<&str>, result: Option<(&str, Option<&str>)>) -> bool {
    match result {
        None => !person && id is None,
        Some((label, key)) => {
            &&& person ==> key is None && label@ == (if signed { "signed_person"@ } else { "owner"@ })
            &&& !person ==> key == id && key is Some && label@ == "agent_key"@
        },
    }
}

pub open spec fn optional_expiry_rule(remaining: Option<Option<u128>>, result: bool) -> bool {
    let timed_live = exists |nanos: u128| remaining == Some(Some(nanos)) && nanos > 0;
    result == (remaining is None || timed_live)
}

pub open spec fn creation_ceiling_rule(live: bool, ceiling: Option<bool>, result: bool) -> bool {
    &&& result ==> live && !(ceiling == Some(false))
    &&& live && (ceiling is None || ceiling == Some(true)) ==> result
}

pub open spec fn creation_recheck_rule(status: u16, key: bool, result: CreationRecheck) -> bool {
    let readable = 200 <= status < 300 || status == 409;
    &&& result is None ==> !readable
    &&& result is Standing ==> readable && !key
    &&& result is StandingAndKey ==> readable && key
}

pub open spec fn approval_scope_refusal_rule(
    missing_grant: bool, unavailable: bool, status: Option<u16>, result: ApprovalScopeRefusal,
) -> bool {
    let connect = missing_grant || status == Some(409);
    let owner = !connect && status == Some(401);
    let retry = !connect && !owner && (unavailable || status == Some(429)
        || (status is Some && 500 <= status->Some_0 <= 599));
    &&& result is ConnectionRequired ==> connect
    &&& result is OwnerRequired ==> owner
    &&& result is Unavailable ==> retry
    &&& result is Forbidden ==> !(connect || owner || retry)
}

pub open spec fn bot_scope_outcome_rule(provider: Option<Result<(), bool>>, result: BotScopeOutcome) -> bool {
    let has_answer = provider is Some;
    let verdict = provider->Some_0;
    let permanent = has_answer && verdict is Err && !verdict->Err_0;
    let accepted = has_answer && verdict is Ok;
    &&& result is Allow ==> accepted
    &&& result is Forbidden ==> permanent
    &&& result is Unavailable ==> !(accepted || permanent)
}

pub open spec fn owner_link_key_route_rule(method: &str, path: &str, result: bool) -> bool {
    let status_read = method@ == "GET"@ && path@ == "/auth/service-authorization"@;
    let link_request = method@ == "POST"@ && path@ == "/auth/service-authorization/start"@;
    &&& result ==> status_read || link_request
    &&& status_read || link_request ==> result
}

pub open spec fn owner_link_selectors_rule(digest_bytes: usize, purpose: Option<&str>, result: bool) -> bool {
    let known = match purpose { Some(purpose) => purpose@ == "skill_catalog"@, None => true };
    &&& result ==> digest_bytes == 64 && known
    &&& digest_bytes == 64 && known ==> result
}

pub open spec fn owner_link_status_rule(unreadable: bool, missing: bool, result: &str) -> bool {
    &&& unreadable ==> result@ == "unknown"@
    &&& !unreadable && missing ==> result@ == "authorization_required"@
    &&& !unreadable && !missing ==> result@ == "authorized"@
}

pub open spec fn owner_review_rule(link_current: bool, confirmed: Option<bool>, missing: bool, result: OwnerReview) -> bool {
    &&& result is Begin ==> link_current && confirmed == Some(true) && missing
    &&& result is Show ==> link_current && confirmed is None
    &&& result is Changed ==> !link_current || (confirmed is Some && !(confirmed == Some(true) && missing))
}

pub open spec fn signed_person_quota_rule(proxy: bool, person: bool, bound: bool, method: &str, path: &str, result: bool) -> bool {
    let vouched = proxy && person && !bound;
    let limits = method@ == "GET"@ && path@ == "/api/v1/account/quota"@;
    &&& result ==> vouched && limits
    &&& vouched && limits ==> result
}

pub open spec fn creation_reader_rule(reader: &Reader, result: Result<ReaderAction, LookupRefusal>) -> bool {
    result == if reader.proof_required && (reader.statement is Some || reader.resource_header) {
        Err(Unauthorized)
    } else if let Some(statement) = reader.statement {
        match (statement, reader.identity) {
            (None, _) => Err(Unauthorized),
            (_, _) if !reader.verifier => Err(Unauthorized),
            (Some(token), None) => Ok(ReaderAction::VerifyStatement(token)),
            (_, Some(StatementResult::Rejected)) => Err(Unauthorized),
            (_, Some(StatementResult::Unavailable)) => Err(Unavailable),
            (_, Some(StatementResult::Verified { subject, person })) => match reader.owner {
                None => Ok(ReaderAction::ReadOwner(subject)),
                Some(Err(())) => Err(Unavailable),
                Some(Ok(Some(owner))) => if subject.0@ =~= owner.0@ {
                    Ok(ReaderAction::ReadyStatement)
                } else {
                    Err(Forbidden)
                },
                Some(Ok(None)) => if person { Ok(ReaderAction::ReadyStatement) } else { Err(Forbidden) },
            },
        }
    } else if let Some(token) = reader.bearer {
        if !agent_key_prefix_rule(token.spec_bytes()) {
            Err(Forbidden)
        } else {
            match reader.key {
                None => Ok(ReaderAction::ResolveKey),
                Some(Err(())) => Err(Unavailable),
                Some(Ok(None)) => Err(Unauthorized),
                Some(Ok(Some((_, None)))) => Err(Forbidden),
                Some(Ok(Some((subject, Some(_))))) => match reader.owner {
                    None => Ok(ReaderAction::ReadOwner(subject)),
                    Some(Err(())) => Err(Unavailable),
                    Some(Ok(Some(owner))) => if subject.0@ =~= owner.0@ {
                        Ok(ReaderAction::ReadyKey)
                    } else {
                        Err(Forbidden)
                    },
                    Some(Ok(None)) => Err(Forbidden),
                },
            }
        }
    } else if reader.trusted {
        Err(Unauthorized)
    } else if reader.cookie is None {
        Err(Unauthorized)
    } else {
        match reader.login {
            None => Ok(ReaderAction::ReadLogin(reader.cookie->Some_0)),
            Some(Err(())) => Err(Unavailable),
            Some(Ok(None)) => Err(Unauthorized),
            Some(Ok(Some(login))) => if !(login.remaining matches Some(nanos) && nanos > 0) {
                Err(Unauthorized)
            } else {
                match reader.owner {
                    None => Ok(ReaderAction::ReadOwner(login.subject)),
                    Some(Err(())) => Err(Unavailable),
                    Some(Ok(None)) => Err(Unauthorized),
                    Some(Ok(Some(owner))) => if login.subject.0@ =~= owner.0@ {
                        Ok(ReaderAction::ReadyBrowser)
                    } else {
                        Err(Unavailable)
                    },
                }
            },
        }
    }
}

pub open spec fn creation_stored_owner_rule(
    tokens: Option<&OwnerGrantCredential>,
    provider: Read<OwnerGrant>,
    ceiling: Option<bool>,
    result: Result<OwnerAction, LookupRefusal>,
) -> bool {
    result == match tokens {
        None => Err(Unavailable),
        Some(tokens) => {
            let nonblank = exists |i: int| 0 <= i < tokens.access_token@.len()
                && !(#[trigger] tokens.access_token@[i]).is_whitespace();
            if !(tokens.remaining_nanos matches Some(nanos) && nanos > 0) {
                Err(Unavailable)
            } else if !nonblank {
                Err(Unavailable)
            } else {
                match provider {
                    None => Ok(OwnerAction::VerifyProvider),
                    Some(Err(())) => Err(Unavailable),
                    Some(Ok(None)) => Err(Forbidden),
                    Some(Ok(Some(grant))) => if !grant.personal {
                        Err(Forbidden)
                    } else if !grant.sandbox {
                        Err(Forbidden)
                    } else if ceiling is Some && !ceiling->Some_0 {
                        Err(Forbidden)
                    } else {
                        Ok(OwnerAction::Ready)
                    },
                }
            }
        },
    }
}

pub open spec fn creation_standing_custody(input: &Standing) -> Result<StandingAction, LookupRefusal> {
    if input.has_owner {
        if input.has_session {
            match input.session {
                None => Ok(StandingAction::ReadSession),
                Some(Err(())) => Err(Unavailable),
                Some(Ok(None)) => Err(Forbidden),
                Some(Ok(Some(session))) => {
                    if !(session.actual_id@ =~= session.expected_id@) {
                        Err(Forbidden)
                    } else if !(session.expected_subject.0@ =~= session.login.subject.0@) {
                        Err(Forbidden)
                    } else if !(session.login.remaining matches Some(nanos) && nanos > 0) {
                        Err(Forbidden)
                    } else if !session.has_current_owner {
                        Err(Unavailable)
                    } else if input.custody is None {
                        Ok(StandingAction::CheckSessionCustody)
                    } else if input.custody == Some(Err(())) {
                        Err(Unavailable)
                    } else {
                        Ok(StandingAction::CheckExpiry)
                    }
                },
            }
        } else if input.custody is None {
            Ok(StandingAction::CheckOwnerCustody)
        } else if input.custody == Some(Err(())) {
            Err(Unavailable)
        } else {
            Ok(StandingAction::CheckExpiry)
        }
    } else {
        match input.statement_owner {
            None => Ok(StandingAction::RecheckStatement),
            Some(Ok(None)) => Ok(StandingAction::CheckExpiry),
            Some(Ok(Some(()))) => Err(Unavailable),
            Some(Err(())) => Err(Unavailable),
        }
    }
}

pub open spec fn creation_standing_rule(input: &Standing, result: Result<StandingAction, LookupRefusal>) -> bool {
    if !(input.initial is None || (input.initial matches Some(Some(nanos)) && nanos > 0)) {
        result == Err(Forbidden)
    } else if input.ceiling is Some && !input.ceiling->Some_0 {
        result == Err(Forbidden)
    } else if input.has_owner && input.owner_check is None {
        result == Ok(StandingAction::VerifyOwner)
    } else if input.has_owner && input.owner_check is Some && input.owner_check->Some_0 is Err {
        result == Err(input.owner_check->Some_0->Err_0)
    } else {
        result == match input.standing {
            None => Ok(StandingAction::ReadStanding),
            Some(Err(())) => Err(Unavailable),
            Some(Ok(erasing)) if erasing => Err(Forbidden),
            Some(Ok(_)) => match creation_standing_custody(input) {
                Ok(StandingAction::CheckExpiry) => match input.final_expiry {
                    None => Ok(StandingAction::CheckExpiry),
                    Some(remaining) => if remaining is None || (remaining matches Some(Some(nanos)) && nanos > 0) {
                        Ok(StandingAction::Ready)
                    } else {
                        Err(Forbidden)
                    },
                },
                earlier => earlier,
            },
        }
    }
}

}
