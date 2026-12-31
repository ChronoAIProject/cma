use cma_service_auth::mongodb_authority::{
    authority_mode_result, resolve_env_observation, MongoAuthorityMode,
};
use cma_service_auth::{
    allows_permission, nonzero_service_id_digit, permission_result, service_id_byte,
    service_id_spelling, valid_service_id, Service,
};
use cma_service_auth::request_audit::Event;
use vstd::prelude::*;

verus! {

pub fn check_service_slug() {
    let slug = Service::EventGateway.slug();
    assert(slug == "cma-event-gateway"); // checks service_slug_rule as service-slug with authority::check_service_slug in authority::gateway_resource_and_permission_labels_are_distinct
}

pub fn check_service_permission_prefix() {
    let prefix = Service::EventGateway.permission_prefix();
    assert(prefix == "cma-eg"); // checks service_permission_prefix_rule as service-permission-prefix with authority::check_service_permission_prefix in authority::gateway_resource_and_permission_labels_are_distinct
}

pub fn check_audit_request_id(event: &Event) {
    let observed = event.request_id();
    let ghost expected = match event {
        Event::Reserve { request_id, .. } => request_id@,
        Event::Bind { request_id, .. } => request_id@,
        Event::Finish { request_id, .. } => request_id@,
    };
    assert(observed@ == expected); // checks audit_request_id_rule as audit-request-id with authority::check_audit_request_id in request_audit::audit_event_public_values_round_trip_with_exact_wire_fields
}

pub fn audit_request_id_keeps_literal_bytes() {
    let event = Event::Finish { request_id: " Finish-C ".to_owned(), status: 65535 };
    let observed = event.request_id();
    proof { reveal_strlit(" Finish-C "); }
    assert(observed@ == " Finish-C "@);
}

pub fn check_authority_mode(value: Option<&str>) {
    let parsed = MongoAuthorityMode::parse(value);
    proof {
        reveal_strlit("isolated");
        reveal_strlit("shared-schema");
    }
    let ghost expected = match value {
        Some(text) => {
            if text@ == "shared-schema"@ {
                Ok(MongoAuthorityMode::SharedSchema)
            } else if text@ != "isolated"@ {
                Err("MongoDB authority mode must be isolated or shared-schema")
            } else {
                Ok(MongoAuthorityMode::Isolated)
            }
        },
        None => Ok(MongoAuthorityMode::Isolated),
    };
    assert(parsed == expected); // checks authority_mode_result as authority_mode with authority::check_authority_mode in authority::mongo_authority_requires_exact_opt_in
}

proof fn authority_mode_literals() {
    reveal_strlit("shared-schema");
    reveal_strlit("shared-schema ");
    reveal_strlit("isolated");
    assert(authority_mode_result(None, Ok(MongoAuthorityMode::Isolated)));
    assert(authority_mode_result(Some("isolated"), Ok(MongoAuthorityMode::Isolated)));
    assert(authority_mode_result(Some("shared-schema"), Ok(MongoAuthorityMode::SharedSchema)));
    assert(authority_mode_result(
        Some("shared-schema "),
        Err("MongoDB authority mode must be isolated or shared-schema"),
    ));
}

pub fn check_authority_environment(observed: Result<Option<&str>, ()>) {
    let resolved = resolve_env_observation(observed);
    proof {
        reveal_strlit("isolated");
        reveal_strlit("shared-schema");
    }
    let ghost expected = match observed {
        Ok(None) => Ok(MongoAuthorityMode::Isolated),
        Ok(Some(label)) if label@ == "isolated"@ => Ok(MongoAuthorityMode::Isolated),
        Ok(Some(label)) if label@ == "shared-schema"@ => Ok(MongoAuthorityMode::SharedSchema),
        Ok(Some(_)) => Err("MongoDB authority mode must be isolated or shared-schema"),
        Err(()) => Err("MongoDB authority mode must be valid UTF-8"),
    };
    assert(resolved == expected); // checks authority_environment_result as authority-environment with authority::check_authority_environment in authority::mongo_authority_observes_the_environment_and_rejects_bad_values
}

pub fn authority_environment_literals() {
    proof {
        reveal_strlit("shared-schema");
        reveal_strlit("shared-schema ");
        reveal_strlit("isolated");
    }
    let absent = resolve_env_observation(Ok(None));
    let shared = resolve_env_observation(Ok(Some("shared-schema")));
    let padded = resolve_env_observation(Ok(Some("shared-schema ")));
    let undecodable = resolve_env_observation(Err(()));
    assert(absent == Ok(MongoAuthorityMode::Isolated));
    assert(shared == Ok(MongoAuthorityMode::SharedSchema));
    assert(padded == Err("MongoDB authority mode must be isolated or shared-schema"));
    assert(undecodable == Err("MongoDB authority mode must be valid UTF-8"));
}

spec fn separator(index: int) -> bool {
    index == 8 || index == 13 || index == 18 || index == 23
}

spec fn invalid_hex(byte: u8) -> bool {
    byte < b'0' || (b'9' < byte && byte < b'a') || b'f' < byte
}

spec fn expected_service_id(bytes: Seq<u8>) -> bool {
    &&& bytes.len() == 36
    &&& !(exists |i: int| 0 <= i < 36 && {
        let byte = #[trigger] bytes[i];
        (separator(i) && byte != b'-') || (!separator(i) && invalid_hex(byte))
    })
    &&& !(forall |i: int| 0 <= i < 36 && !separator(i) ==> (#[trigger] bytes[i]) == b'0')
}

pub fn check_service_id(bytes: &[u8]) {
    let accepted = valid_service_id(bytes);
    proof {
        assert forall |i: int| 0 <= i < 36 implies
            service_id_byte(i, #[trigger] bytes@[i]) ==
                (if separator(i) { bytes@[i] == b'-' } else { !invalid_hex(bytes@[i]) })
        by {
        }
        assert forall |i: int| 0 <= i < 36 implies
            nonzero_service_id_digit(i, #[trigger] bytes@[i]) ==
                (!separator(i) && bytes@[i] != b'0')
        by {
        }
    }
    assert(accepted == expected_service_id(bytes@)); // checks service_id_spelling as service_id with authority::check_service_id in authority::service_key_constructor_requires_a_lowercase_hyphenated_nonnil_uuid
}

proof fn service_id_literals() {
    let nil = Seq::new(36, |i: int| if separator(i) { b'-' } else { b'0' });
    let valid = nil.update(35, b'f');
    assert(!service_id_spelling(nil));
    assert forall |i: int| 0 <= i < 36 implies service_id_byte(i, #[trigger] valid[i]) by {
        assert(valid[i] == if i == 35 { b'f' } else { nil[i] });
    }
    assert(valid[35] == b'f');
    assert(nonzero_service_id_digit(35, valid[35]));
    assert(service_id_spelling(valid));
    assert(!service_id_spelling(valid.drop_last()));
    assert(!service_id_spelling(valid.push(b'0')));
    let uppercase = valid.update(35, b'F');
    assert(uppercase[35] == b'F');
    assert(!service_id_spelling(uppercase));
    let moved_separator = valid.update(23, b'0');
    assert(moved_separator[23] == b'0');
    assert(!service_id_spelling(moved_separator));
}

pub fn check_exact_permission(grants: &[String], requested: &str, admin: &str) {
    let allowed = allows_permission(grants, requested, admin);
    let ghost missing = forall |i: int| 0 <= i < grants@.len()
        ==> (#[trigger] grants@[i])@ != requested@ && (grants@[i])@ != admin@;
    assert(allowed == !missing); // checks permission_result as exact_permission with authority::check_exact_permission in authority::both_principals_require_an_exact_permission_or_the_configured_admin_grant
}

proof fn exact_permission_literals(requested: String, admin: String, other: String)
    requires requested@ != admin@, requested@ != other@, admin@ != other@,
{
    assert(permission_result(Seq::<String>::empty(), requested@, admin@, false));
    assert(permission_result(seq![other, other], requested@, admin@, false));
    assert(permission_result(seq![other, other, requested], requested@, admin@, true));
    assert(permission_result(seq![other, admin], requested@, admin@, true));
}

}
