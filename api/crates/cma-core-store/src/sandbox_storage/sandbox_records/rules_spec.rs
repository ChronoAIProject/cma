use vstd::std_specs::iter::IteratorSpec;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn present_text(stored: Option<&str>, value: &str) -> bool {
    stored is Some && stored->0@ == value@
}

pub open spec fn nullable_text(stored: TextColumn<'_>, value: Option<&str>) -> bool {
    match value {
        Some(value) => stored matches TextColumn::Text(text) && text@ == value@,
        None => stored is Null,
    }
}

pub open spec fn nullable_text_rule(stored: TextColumn<'_>, value: Option<&str>, matches: bool) -> bool {
    matches == nullable_text(stored, value)
}

pub open spec fn sandbox_identity_rule(
    stored: SandboxIdentity<Option<&str>, TextColumn<'_>>, value: SandboxIdentity<&str, Option<&str>>,
    matches: bool,
) -> bool {
    matches == {
        &&& present_text(stored.status, value.status)
        &&& present_text(stored.id, value.id)
        &&& present_text(stored.owner, value.owner)
        &&& present_text(stored.name, value.name)
        &&& present_text(stored.origin_type, value.origin_type)
        &&& nullable_text(stored.origin_launch, value.origin_launch)
        &&& (nullable_text(stored.origin_operation, value.origin_operation)
            || (stored.origin_operation is Missing && value.origin_operation is None))
        &&& nullable_text(stored.runtime_version, value.runtime_version)
    }
}

pub open spec fn sandbox_progress_rule(
    stored: SandboxProgress<Option<&str>, Option<i64>, TextColumn<'_>>, value: SandboxProgress<&str, i64, Option<&str>>,
    matches: bool,
) -> bool {
    matches == {
        &&& present_text(stored.updated_at, value.updated_at)
        &&& present_text(stored.work_ready_at, value.work_ready_at)
        &&& stored.revision == Some(value.revision)
        &&& nullable_text(stored.retired_at, value.retired_at)
        &&& nullable_text(stored.purge_after, value.purge_after)
        &&& nullable_text(stored.lease_expires_at, value.lease_expires_at)
    }
}

pub open spec fn work_hint_rule(stored: Option<bool>, claimed: bool, matches: bool) -> bool {
    matches == (stored is Some && (claimed ==> stored->0))
}

pub open spec fn sandbox_work_columns_rule<T>(lease_expiry: Option<T>, columns: (bool, Option<T>)) -> bool {
    &&& (columns.0 <==> lease_expiry is Some)
    &&& columns.1 == lease_expiry
}

pub open spec fn control_character(scalar: char) -> bool {
    (scalar as u32) < 32 || 127 <= (scalar as u32) < 160
}

pub open spec fn origin_key_rule(key: Seq<char>, admitted: bool) -> bool {
    admitted == {
        &&& (exists |i: int| 0 <= i < key.len() && !(#[trigger] key[i]).is_whitespace())
        &&& vstd::utf8::encode_utf8(key).len() <= 128
        &&& (forall |i: int| 0 <= i < key.len() ==> !control_character(#[trigger] key[i]))
    }
}

pub open spec fn row_route_rule(quarantined: bool, sealed: bool, route: RowRoute) -> bool {
    match route {
        RowRoute::Refuse => quarantined,
        RowRoute::Original => !quarantined && sealed,
        RowRoute::Consume => !quarantined && !sealed,
    }
}

pub open spec fn new_row_rule(
    origin: Option<&str>, fingerprint: Option<&[u8]>, result: Result<NewRow, NewRowRefusal>,
) -> bool {
    let sound = fingerprint matches Some(digest) && crate::rules::lower_hex_rule(digest@, true);
    match result {
        Ok(NewRow::Admitted) => origin is Some && sound,
        Ok(NewRow::Plain) => origin is None && (fingerprint is None || sound),
        Err(NewRowRefusal::NeedsAdmission) => origin is Some && fingerprint is None,
        Err(NewRowRefusal::Fingerprint) => fingerprint is Some && !sound,
    }
}

pub open spec fn replacement_row_rule<E>(archive: Option<Option<&E>>, allowed: bool) -> bool {
    !allowed <==> archive == Some(None::<&E>)
}

/// The generation is read only from a row with the right identity. It then has one answer.
#[verifier::prophetic]
pub open spec fn sandbox_generation_answers<E, F: FnOnce() -> Result<bool, E>>(identity: bool, generation: F) -> bool {
    identity ==> crate::rules::answers_one_result(generation)
}

#[verifier::prophetic]
pub open spec fn sandbox_row_rule<E, F: FnOnce() -> Result<bool, E>>(
    identity: bool, generation: F, progress: bool, hint: bool, agrees: Result<bool, E>,
) -> bool {
    if identity {
        exists |same: Result<bool, E>| #[trigger] generation.ensures((), same)
            && if same == Ok::<bool, E>(true) { agrees == Ok::<bool, E>(progress && hint) } else { agrees == same }
    } else {
        agrees == Ok::<bool, E>(false)
    }
}

pub open spec fn admitted_profile_rule(named: bool, valid: bool, digest: bool, agrees: bool) -> bool {
    agrees <==> named && valid && digest
}

pub open spec fn new_row_refusal_rule(refusal: NewRowRefusal, text: &str) -> bool {
    &&& (refusal is NeedsAdmission ==> text@ == "origin-bound sandboxes require atomic admission"@)
    &&& (refusal is Fingerprint ==> text@ == "sandbox admission fingerprint is invalid"@)
}

}
