verus! {

pub open spec fn unavailable_detail_rule(error: &StoreError, detail: Option<&str>) -> bool {
    match *error {
        StoreError::Unavailable(message) => detail is Some && detail->Some_0@ == message@,
        _ => detail is None,
    }
}

pub open spec fn sealed_credential_rule(schema: i64, generation: i64, ids: (&str, &str), row: CustodyRow) -> bool {
    &&& row is Unsupported <==> schema != 1 || generation <= 0
    &&& row is Usable <==> schema == 1 && 0 < generation && ids.0@ == ids.1@
}

pub open spec fn waiting_revocation_rule(row: RevocationRow<'_>, result: CustodyRow) -> bool {
    let complete = row.schema == 1 && cma_runtime_wire::nonblank_text_rule(row.sandbox@, true)
        && cma_runtime_wire::nonblank_text_rule(row.owner@, true) && row.key_valid;
    &&& result is Unsupported <==> !complete
    &&& result is Usable <==> complete && row.ids.0@ == row.ids.1@
}

pub open spec fn recorded_secret_rule(recorded: RecordedSecret<'_>, digest: Option<&str>, proved: bool) -> bool {
    proved == match recorded {
        RecordedSecret::Issued => true,
        RecordedSecret::InKeyName(name) => digest is Some && name@ == "provided-"@ + digest->Some_0@,
        RecordedSecret::Digest(stored) => digest is Some && stored@ == digest->Some_0@,
    }
}

pub open spec fn credential_source_rule(
    accepted: bool, managed: bool, route_valid: Option<bool>, secret_proved: bool, fits: bool,
) -> bool {
    fits == (accepted && secret_proved && (route_valid is Some ==> managed && route_valid == Some(true)))
}

pub open spec fn usable_credential_rule(credential: CustodyCredential<'_>, usable: bool) -> bool {
    let (issued, expires) = (credential.issued, credential.expires);
    let named = cma_runtime_wire::nonblank_text_rule(credential.sandbox@, true)
        && cma_runtime_wire::nonblank_text_rule(credential.owner@, true);
    let lifetime = issued is Some
        && (credential.managed ==> expires is Some && issued->Some_0 < expires->Some_0);
    usable == (named && 0 < credential.generation && credential.key_valid && 0 < credential.state_version
        && credential.fits_source && lifetime
        && crate::rules::lower_hex_rule(credential.fingerprint@, true))
}

pub open spec fn signed_generation_rule(generation: u64, stored: Option<i64>) -> bool {
    match stored {
        Some(stored) => stored as int == generation as int,
        None => i64::MAX < generation,
    }
}

pub open spec fn direct_custody_rule(managed: bool, admitted: bool) -> bool {
    admitted == !managed
}

}
