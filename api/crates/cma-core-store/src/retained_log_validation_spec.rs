use crate::agent_log_segments::publication::rules::{
    publication_record_byte_width_rule, publication_record_coordinates_rule,
    publication_record_version_rule,
};
use crate::agent_log_storage::publication_admission::rules::{
    exact_publication_receipt, publication_receipt_inputs,
};
use crate::rules::{lower_hex_rule, segment_digest_shape_rule};

verus! {

#[verifier::prophetic]
pub open spec fn publication_observation_ready<F: FnOnce() -> bool>(observe: F) -> bool {
    observe.requires(()) && !(observe.ensures((), false) && observe.ensures((), true))
}

pub open spec fn optional_log_digest(shape: Option<(bool, usize)>) -> bool {
    match shape {
        Some((generic, bytes)) => segment_digest_shape_rule(generic, bytes, true),
        None => true,
    }
}

#[verifier::prophetic]
pub open spec fn retained_publication_record_rule<I: FnOnce() -> bool, T: FnOnce() -> bool>(
    record: PublicationRecordChecks<'_>, maximum: i64, identity: I, parsed: T, valid: bool,
) -> bool {
    valid == {
        &&& publication_record_version_rule(record.version, record.agent_digest.is_some(), true)
        &&& optional_log_digest(record.agent_digest)
        &&& lower_hex_rule(record.incarnation@, true)
        &&& publication_record_byte_width_rule(record.agent@, record.key@, record.appended_at@, true)
        &&& identity.ensures((), true)
        &&& segment_digest_shape_rule(record.fingerprint.0, record.fingerprint.1, true)
        &&& segment_digest_shape_rule(record.result_digest.0, record.result_digest.1, true)
        &&& parsed.ensures((), true)
        &&& publication_record_coordinates_rule(record.coordinates, maximum, true)
        &&& optional_log_digest(record.previous_seal)
    }
}

#[verifier::prophetic]
pub open spec fn admission_parser_ready<'a, P: FnOnce(&'a str, &'a str) -> (bool, bool)>(
    receipt: &Stored<'a>, admitted_at: &'a str, parse: P,
) -> bool {
    let inputs = (receipt.request.appended_at, admitted_at);
    publication_receipt_inputs(receipt, true) ==> (
        parse.requires(inputs) && forall |a: (bool, bool), b: (bool, bool)|
            #[trigger] parse.ensures(inputs, a) && #[trigger] parse.ensures(inputs, b) ==> a == b
    )
}

#[verifier::prophetic]
pub open spec fn retained_admission_record_rule<'a, P: FnOnce(&'a str, &'a str) -> (bool, bool)>(
    receipt: &Stored<'a>, admitted_at: &'a str, parse: P, valid: bool,
) -> bool {
    if publication_receipt_inputs(receipt, true) {
        exists |stamps: (bool, bool)|
            #[trigger] parse.ensures((receipt.request.appended_at, admitted_at), stamps)
                && exact_publication_receipt(receipt, stamps.0, stamps.1, valid)
    } else {
        !valid
    }
}

}
