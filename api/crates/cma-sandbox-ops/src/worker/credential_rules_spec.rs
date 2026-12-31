verus! {
pub open spec fn pending_replacement_rule<'a, L>(
    lease: Option<&L>,
    source: CredentialSourceIdentity<'_>,
    generation: u64,
    pending: Option<CredentialAuthorityIdentity<'a>>,
    previous_key: Option<&str>,
    result: Option<&'a str>,
) -> bool {
    let has_scope = lease.is_none()
        && (source is Managed || source is ManagedConnection)
        && pending.is_some()
        && pending.unwrap().generation == generation
        && (previous_key.is_none() || previous_key.unwrap()@ != pending.unwrap().provider_key_id@);
    &&& result.is_some() <==> has_scope
    &&& result.is_some() ==> result.unwrap()@ == pending.unwrap().grant_fingerprint@
}

pub open spec fn credential_delivery_rule<'a, R>(
    evidence: CredentialDeliveryEvidence<'a, R>,
    supplied: CredentialAuthorityIdentity<'_>,
    at: &[u8],
    result: Option<&'a R>,
) -> bool {
    let current = evidence.status is Active
        && evidence.runtime.is_some()
        && evidence.pending.is_some()
        && crate::credential_material_rules::credential_authority_facts(evidence.pending.unwrap())
            == crate::credential_material_rules::credential_authority_facts(supplied)
        && evidence.generation == supplied.generation
        && (evidence.previous_key.is_none() || evidence.previous_key.unwrap()@ != supplied.provider_key_id@)
        && !cma_types::content_digest::order::lex_less(at@, evidence.updated_at@);
    &&& result.is_some() <==> current
    &&& result.is_some() ==> result == evidence.runtime
}

pub open spec fn credential_publication_rule<'a>(
    source: CredentialSourceIdentity<'_>,
    previous_key: Option<&'a str>,
    result: CredentialPublication<'a>,
) -> bool {
    let managed = source is Managed || source is ManagedConnection;
    match result {
        CredentialPublication::Managed(key) => managed && key == previous_key,
        CredentialPublication::Supplied(key) => !managed && previous_key == Some(key),
        CredentialPublication::MissingPrevious => !managed && previous_key.is_none(),
    }
}

pub open spec fn credential_retains_debt_rule(previous_key: &str, debt_key: &str, result: bool) -> bool {
    result == (previous_key@ != debt_key@)
}

pub open spec fn credential_scope_rule(pending_scope: &str, effective_scope: &str, result: bool) -> bool {
    result == (pending_scope@ == effective_scope@)
}
pub open spec fn rotation_generation_rule(generation: u64, result: Option<u64>) -> bool {
    (generation == 0 && result.is_none()) || (generation > 0 && result == Some(generation))
}
pub open spec fn credential_revision_rule(revision: u64, result: Option<u64>) -> bool {
    (revision == u64::MAX && result.is_none())
        || (revision < u64::MAX && result.is_some() && result.unwrap() as int == revision as int + 1)
}
pub open spec fn managed_delivery_valid_rule(now: u64, expires: Option<u64>, margin: u64, result: bool) -> bool {
    result == (expires.is_some() && expires.unwrap() as int > now as int + margin as int)
}
pub open spec fn credential_rotation_due_rule(issued: u64, expiration: u64, age: u64, margin: u64, result: Option<u64>) -> bool {
    let age_due = issued as int + age as int;
    let expiry_due = expiration as int - margin as int;
    if age_due > u64::MAX || expiry_due < 0 { result.is_none() } else {
        result.is_some() && result.unwrap() as int <= age_due && result.unwrap() as int <= expiry_due
            && (result.unwrap() as int == age_due || result.unwrap() as int == expiry_due)
    }
}

pub open spec fn credential_rotation_receiver_rule(
    sandbox: &str,
    stored: (Option<u64>, Option<&str>),
    observed: (&str, u64, &str),
    result: bool,
) -> bool {
    result <==> (
        stored.0.is_some() && stored.1.is_some()
        && (sandbox@, stored.0.unwrap(), stored.1.unwrap()@) == (observed.0@, observed.1, observed.2@)
    )
}

pub open spec fn credential_rotation_receipt_rule(
    sent: (u64, &str),
    received: (u64, &str),
    installed: bool,
    result: bool,
) -> bool {
    result <==> (installed && (sent.0, sent.1@) == (received.0, received.1@))
}


pub open spec fn displaced_credential_readback_rule(
    observed: Option<(MaterialOwner<'_>, CredentialAuthorityIdentity<'_>)>,
    expected: (MaterialOwner<'_>, CredentialAuthorityIdentity<'_>),
    result: bool,
) -> bool {
    result <==> match observed {
        Some((owner, authority)) => {
            &&& (owner.sandbox@, owner.owner@) == (expected.0.sandbox@, expected.0.owner@)
            &&& crate::credential_material_rules::credential_source_facts(owner.source)
                == crate::credential_material_rules::credential_source_facts(expected.0.source)
            &&& crate::credential_material_rules::credential_authority_facts(authority)
                == crate::credential_material_rules::credential_authority_facts(expected.1)
        }
        None => false,
    }
}

}
