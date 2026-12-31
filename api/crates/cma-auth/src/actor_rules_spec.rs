use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn actor_grant_rule(authority: &ActorAuthority, result: Option<GrantFields>) -> bool {
    let eligible = authority.active && !authority.revoked
        && authority.subject is Some && authority.incarnation is Some;
    match result {
        None => !eligible,
        Some(grant) => eligible
            && grant.link_id@ =~= authority.link_id@
            && grant.subject == authority.subject->Some_0
            && grant.incarnation@ =~= authority.incarnation->Some_0@
            && ((grant.scope is BotManagement) == (authority.activation is LegacyChatProof))
            && ((grant.scope is OrdinaryCma) == (authority.activation is BrowserConsent)),
    }
}

pub open spec fn owned_actor_grant_rule(fields: &GrantFields, grant: &ActorGrant) -> bool {
    grant.grant_id@ =~= fields.link_id@
        && grant.subject.0@ =~= fields.subject.0@
        && grant.credential_incarnation@ =~= fields.incarnation@
        && grant.scope == fields.scope
}

pub open spec fn optional_text_agrees(left: Option<&str>, right: Option<&str>) -> bool {
    (left is None && right is None)
        || (left is Some && right is Some && left->Some_0@ =~= right->Some_0@)
}

pub open spec fn retained_subject_agrees(left: Option<&SubjectId>, right: Option<&SubjectId>) -> bool {
    (left is None && right is None)
        || (left is Some && right is Some && left->Some_0.0@ =~= right->Some_0.0@)
}

pub open spec fn same_actor_authority_rule(
    left: &ActorAuthority,
    right: &ActorAuthority,
    actor_matches: bool,
    result: bool,
) -> bool {
    result == (left.active && right.active && !(left.revoked || right.revoked)
        && actor_matches && left.link_id@ =~= right.link_id@
        && retained_subject_agrees(left.subject, right.subject)
        && optional_text_agrees(left.incarnation, right.incarnation)
        && left.activation == right.activation)
}

pub open spec fn actor_opaque_id(value: &str) -> bool {
    let bytes = value.spec_bytes();
    bytes.len() == 32
        && forall |i: int| 0 <= i < bytes.len() ==> crate::rules::token_byte_rule(#[trigger] bytes[i])
}

pub open spec fn actor_confirmation_entry_rule(
    authority: &ActorAuthority,
    retained_actor: &ActorIdentity, requested_actor: &ActorIdentity,
    retained_revision: u64, requested_revision: u64,
    requested_subject: &SubjectId, entry: ActorConfirmationEntry,
) -> bool {
    let principal = authority.activation is LegacyChatProof
        && !authority.revoked
        && crate::actor_wakeup_rules::wakeup_actor_identity(retained_actor, requested_actor)
        && (authority.subject matches Some(subject) && subject.0@ == requested_subject.0@);
    let active = principal && authority.active && 0 < requested_revision <= retained_revision;
    let pending = principal && !authority.active && requested_revision == retained_revision;
    match entry {
        ActorConfirmationEntry::CheckActiveCode => active,
        ActorConfirmationEntry::CheckPendingExpiry => pending,
        ActorConfirmationEntry::Refuse => !active && !pending,
    }
}

pub open spec fn actor_confirmation_window_rule(
    expires_at: u64, observed_at: u64, failures: u8, admitted: bool,
) -> bool {
    admitted <==> observed_at < expires_at && failures < 5
}

pub open spec fn actor_confirmation_action_rule(
    entry: ActorConfirmationEntry, retained_digest: Option<&str>, presented_digest: Option<&str>,
    revision: u64, failures: u8, action: ActorConfirmationAction,
) -> bool {
    let matches_code = retained_digest matches Some(stored) && presented_digest matches Some(observed)
        && stored@ == observed@;
    let pending = entry is CheckPendingExpiry;
    let active = entry is CheckActiveCode;
    match action {
        ActorConfirmationAction::Refuse => entry is Refuse || (active && !matches_code),
        ActorConfirmationAction::ReuseAfterCustody => active && matches_code,
        ActorConfirmationAction::RecordFailure { revision: next, failures: spent } =>
            pending && !matches_code && next as int == revision as int + 1 && spent as int == failures as int + 1,
        ActorConfirmationAction::ActivateAfterCustody { revision: next } =>
            pending && matches_code && next as int == revision as int + 1,
    }
}

pub open spec fn actor_sender_field_shape(value: &str, max_bytes: usize) -> bool {
    &&& 0 < value.spec_bytes().len() <= max_bytes
    &&& forall |i: int| 0 <= i < value@.len() ==>
        crate::actor_wakeup_rules::wakeup_scalar_allowed(#[trigger] value@[i])
}

pub open spec fn actor_sender_field_rule(value: &str, max_bytes: usize, allowed: bool) -> bool {
    allowed <==> actor_sender_field_shape(value, max_bytes)
}

pub open spec fn actor_sender_identity_rule(identity: &ActorIdentity, allowed: bool) -> bool {
    allowed <==> actor_sender_field_shape(identity.binding, 512)
        && actor_sender_field_shape(identity.channel, 512)
        && actor_sender_field_shape(identity.conversation, 512)
        && actor_sender_field_shape(identity.actor, 512)
        && actor_sender_field_shape(identity.platform, 32)
}

pub open spec fn actor_record_key_rule(stored: &str, derived: &str, matches: bool) -> bool {
    matches <==> stored@ == derived@
}

pub open spec fn actor_record_checks_rule<O, C, W>(
    origin: Option<O>, consent: Option<C>, wakeup: Option<W>,
    checks: [Option<ActorRecordCheck<O, C, W>>; 3],
) -> bool {
    &&& match checks@[0] {
        Some(ActorRecordCheck::Origin(value)) => origin == Some(value),
        None => origin is None,
        _ => false,
    }
    &&& match checks@[1] {
        Some(ActorRecordCheck::Consent(value)) => consent == Some(value),
        None => consent is None,
        _ => false,
    }
    &&& match checks@[2] {
        Some(ActorRecordCheck::Wakeup(value)) => wakeup == Some(value),
        None => wakeup is None,
        _ => false,
    }
}

pub open spec fn actor_link_fields_rule(facts: &ActorLinkFacts, result: Result<(), StoreError>) -> bool {
    let authority = facts.authority;
    let active_evidence = (authority.activation is LegacyChatProof && facts.confirmation_digest is Some)
        || (authority.activation is BrowserConsent && facts.consent_approved);
    let valid = facts.actor_key_matches && actor_opaque_id(authority.link_id)
        && 1 <= facts.revision <= 9_223_372_036_854_775_807
        && ((authority.subject is Some) == (authority.incarnation is Some))
        && (authority.incarnation is Some ==> authority.incarnation->Some_0@.len() > 0)
        && (authority.active ==> !authority.revoked && authority.subject is Some && active_evidence)
        && (facts.confirmation_digest is Some
            ==> crate::rules::issued_token_rule(facts.confirmation_digest->Some_0.spec_bytes()));
    match result {
        Ok(()) => valid,
        Err(error) => !valid && crate::fencing::malformed_record_error(error, "actor link authority is invalid"),
    }
}

pub open spec fn browser_consent_rule(facts: &BrowserConsentFacts, result: Result<(), StoreError>) -> bool {
    let valid = facts.activation is BrowserConsent && facts.has_subject
        && crate::rules::issued_token_rule(facts.attempt_digest.spec_bytes())
        && crate::rules::issued_token_rule(facts.browser_digest.spec_bytes())
        && actor_opaque_id(facts.csrf_token)
        && 1 <= facts.review_revision <= facts.revision;
    match result {
        Ok(()) => valid,
        Err(error) => !valid && crate::fencing::malformed_record_error(error, "browser delegation evidence is invalid"),
    }
}

pub open spec fn actor_wakeup_rule(origin: bool, notification_id: &str, result: Result<(), StoreError>) -> bool {
    let valid = origin && crate::rules::issued_token_rule(notification_id.spec_bytes());
    match result {
        Ok(()) => valid,
        Err(error) => !valid && crate::fencing::malformed_record_error(error, "actor wakeup is invalid"),
    }
}


pub open spec fn actor_origin_source_rule<E>(
    facts: &ActorOriginFacts, source: Result<(), E>, result: Result<(), StoreError>,
) -> bool {
    &&& (source is Err ==> (result matches Err(StoreError::Unavailable(detail))
        && detail@ == "actor link store is unavailable"@))
    &&& source is Ok ==> actor_origin_rule(facts, result)
}

pub open spec fn actor_origin_rule(facts: &ActorOriginFacts, result: Result<(), StoreError>) -> bool {
    let valid = facts.binding_generation > 0
        && 1 <= facts.provider_conversation.spec_bytes().len() <= 512
        && facts.sandbox_agent.spec_bytes().len() > 0 && facts.worktree.spec_bytes().len() > 0
        && facts.event_channel@ =~= facts.actor_channel@
        && facts.event_conversation@ =~= facts.actor_conversation@
        && (facts.event_provider_conversation is Some
            ==> facts.event_provider_conversation->Some_0@ =~= facts.provider_conversation@)
        && 1 <= facts.reply_ref.spec_bytes().len() <= 8192
        && facts.reply_expires_at > 0;
    match result {
        Ok(()) => valid,
        Err(error) => !valid && crate::fencing::malformed_record_error(error, "actor link origin is invalid"),
    }
}

}
