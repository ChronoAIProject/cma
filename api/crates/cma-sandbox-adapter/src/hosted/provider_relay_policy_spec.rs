verus! {

pub open spec fn provider_relay_origin_rule(origin: RelayOrigin, result: bool) -> bool {
    result == {
        &&& origin.scheme@ == "https"@
        &&& origin.host is Some
        &&& origin.username@.len() == 0
        &&& origin.password is None
        &&& origin.query is None
        &&& origin.fragment is None
        &&& (origin.path@.len() == 0 || origin.path@ == "/"@)
    }
}

pub open spec fn relay_envelope_byte(value: Seq<u8>, provenance: Seq<u8>, position: int) -> bool {
    let byte = value[position];
    let separator = value.len() - 65;
    if position < 7 {
        byte == (b"cma_pt_"@)[position]
    } else if position < separator {
        byte != 95 && byte == provenance[position - 7]
    } else if position == separator {
        byte == 95
    } else {
        48 <= byte <= 57 || 97 <= byte <= 102
    }
}

pub open spec fn provider_relay_envelope_rule(value: Seq<u8>, provenance: Seq<u8>, result: bool) -> bool {
    result == (value.len() == provenance.len() + 72
        && forall |position: int| 0 <= position < value.len() ==>
            #[trigger] relay_envelope_byte(value, provenance, position))
}

pub open spec fn provider_relay_admission_rule(
    origin: RelayOrigin,
    value: Seq<u8>,
    provenance: Seq<u8>,
    result: bool,
) -> bool {
    result == (provider_relay_origin_rule(origin, true)
        && provider_relay_envelope_rule(value, provenance, true))
}

pub open spec fn provider_relay_identity_rule(
    left: Option<RelayIdentity>, right: Option<RelayIdentity>, result: bool,
) -> bool {
    result == match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => left.origin@ == right.origin@
            && left.endpoint@ == right.endpoint@ && left.credential@ == right.credential@,
        _ => false,
    }
}

}
