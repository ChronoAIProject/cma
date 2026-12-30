use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn audit_principal_rule(caller: Option<&str>, principal: &str, status: u16) -> bool {
    let authorized = super::audit::field_text(caller) == Some(principal@);
    (authorized ==> status == 204) && (!authorized ==> status == 403)
}

pub open spec fn audit_request_id_rule(requested: &str, normalized: Option<&str>, result: bool) -> bool {
    result == (super::audit::field_text(normalized) == Some(requested@))
}

pub open spec fn audit_lookup_rule(principal: &str, stored: Result<Option<Option<&str>>, ()>, status: u16) -> bool {
    let failed = stored is Err;
    let foreign = match stored {
        Ok(Some(writer)) => super::audit::field_text(writer) != Some(principal@),
        _ => false,
    };
    (failed ==> status == 503) && (foreign ==> status == 409) && (!(failed || foreign) ==> status == 204)
}

pub open spec fn audit_reserve_rule(method: &str, route: &str, result: bool) -> bool {
    let allowed = set!["GET"@, "HEAD"@, "POST"@, "PATCH"@, "PUT"@, "DELETE"@].contains(method@);
    result == (allowed && super::safe_audit_route_rule(route, true))
}

pub open spec fn audit_bind_replay_rule(observed: BindIdentity, requested: BindIdentity, result: bool) -> bool {
    result == (observed.subject@ == requested.subject@
        && super::audit::field_text(observed.owner) == super::audit::field_text(requested.owner)
        && super::audit::field_text(observed.channel) == super::audit::field_text(requested.channel)
        && super::audit::field_text(observed.credential_kind) == super::audit::field_text(requested.credential_kind)
        && super::audit::field_text(observed.actor_scope) == super::audit::field_text(requested.actor_scope))
}

pub open spec fn audit_finish_admission_rule(has_attempt: bool, status: u16, result: u16) -> bool {
    let valid = status == 101 || 200 <= status <= 599;
    (!has_attempt ==> result == 404) && ((has_attempt && !valid) ==> result == 400)
        && ((has_attempt && valid) ==> result == 204)
}

pub open spec fn audit_finish_replay_rule(same_outcome: bool, stored: Option<&str>, expected: &str, result: bool) -> bool {
    result == (same_outcome && match stored { Some(text) => text@ == expected@, None => false })
}

pub open spec fn audit_subject_rule(value: &str, result: bool) -> bool {
    result == (1 <= value.spec_bytes().len() <= 256
        && super::target_text::unpadded(value@) && !super::target_text::has_control(value@))
}

pub open spec fn audit_identity_tags_rule(
    subject: &str, owner: Option<&str>, organization: bool, client: AuditClient,
    credential: AuditCredential, result: Option<IdentityTags>,
) -> bool {
    let owner_ok = match owner {
        Some(owner) => organization && audit_subject_rule(owner, true),
        None => !organization,
    };
    let authorized = audit_subject_rule(subject, true) && owner_ok && ((client is Web) == (credential is WebSession));
    match result {
        None => !authorized,
        Some(tags) => authorized
            && (tags.channel@ == "web"@) == (client is Web)
            && (tags.channel@ == "api"@) == (client is Api)
            && (tags.channel@ == "cli"@) == (client is Cli)
            && (tags.channel@ == "sdk"@) == (client is Sdk)
            && (tags.credential@ == "web_session"@) == (credential is WebSession)
            && (tags.credential@ == "bearer"@) == (credential is Bearer)
            && (tags.credential@ == "agent_key"@) == (credential is OwnerKey)
            && (tags.scope@ == "organization"@) == organization
            && (tags.scope@ == "personal"@) == !organization,
    }
}

pub open spec fn audit_reserve_effect_rule(
    method: &str, route: &str, stored: Option<ReservedRequest>, effect: AuditEffect,
) -> bool {
    let approved = audit_reserve_rule(method, route, true);
    let replay = match stored {
        Some(row) => super::audit::field_text(row.method) == Some(method@)
            && super::audit::field_text(row.route) == Some(route@),
        None => false,
    };
    match effect {
        AuditEffect::Persist => approved && stored is None,
        AuditEffect::Reply(status) =>
            (!approved && status == 400)
            || (approved && stored is Some && ((replay && status == 204) || (!replay && status == 409))),
    }
}

pub open spec fn audit_finish_effect_rule(
    pending: bool, same_outcome: bool, stored: Option<&str>, requested: &str, effect: AuditEffect,
) -> bool {
    let replay = same_outcome && super::audit::field_text(stored) == Some(requested@);
    match effect {
        AuditEffect::Persist => pending,
        AuditEffect::Reply(status) => !pending && ((replay && status == 204) || (!replay && status == 409)),
    }
}

}
