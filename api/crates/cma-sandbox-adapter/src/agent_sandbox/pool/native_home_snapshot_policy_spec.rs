verus! {

pub open spec fn snapshot_retains_evidence_rule(previous: Option<&str>, current: Option<&str>, result: bool) -> bool {
    result <==> match (previous, current) {
        (None, _) => true,
        (Some(previous), Some(current)) => previous@ == current@,
        (Some(_), None) => false,
    }
}

pub open spec fn snapshot_ready_progress_rule(previous: bool, current: bool, result: bool) -> bool {
    result <==> (previous ==> current)
}

pub open spec fn snapshot_requires_source_rule(creation_time: Option<&str>, result: bool) -> bool {
    result <==> creation_time.is_none()
}

pub open spec fn snapshot_content_lookup_rule(
    content: Option<&str>, ready: bool, result: SnapshotContentLookup,
) -> bool {
    match (content, result) {
        (Some(name), SnapshotContentLookup::Named(actual)) => name@ == actual@,
        (None, SnapshotContentLookup::MissingReadyContent) => ready,
        (None, SnapshotContentLookup::Pending) => !ready,
        _ => false,
    }
}

pub open spec fn snapshot_has_ready_handle_rule(ready: bool, handle: Option<&str>, result: bool) -> bool {
    result <==> (ready ==> handle.is_some())
}

pub open spec fn snapshot_ascii_alphanumeric(byte: u8) -> bool {
    (48 <= byte && byte <= 57) || (65 <= byte && byte <= 90) || (97 <= byte && byte <= 122)
}

pub open spec fn snapshot_label_syntax_rule(bytes: usize, first: Option<u8>, last: Option<u8>, result: bool) -> bool {
    result <==> 1 <= bytes && bytes <= 63
        && (match first { Some(byte) => snapshot_ascii_alphanumeric(byte), None => false })
        && (match last { Some(byte) => snapshot_ascii_alphanumeric(byte), None => false })
}

pub open spec fn snapshot_label_byte_rule(byte: u8, result: bool) -> bool {
    result <==> snapshot_ascii_alphanumeric(byte) || byte == 45 || byte == 95 || byte == 46
}

pub open spec fn snapshot_subdomain_rule(bytes: usize, labels_valid: bool, result: bool) -> bool {
    result <==> 1 <= bytes && bytes <= 253 && labels_valid
}

pub open spec fn snapshot_identity_text_rule(value: &str, trimmed: &str, contains_control: bool, result: bool) -> bool {
    result <==> value@.len() > 0 && value@ == trimmed@ && !contains_control
}

pub open spec fn snapshot_already_exists_rule(code: u16, reason: &str, result: bool) -> bool {
    result <==> code == 409 && reason@ == "AlreadyExists"@
}

pub open spec fn snapshot_exact_fields_rule(
    observed: (Option<&str>, Option<&str>, Option<&str>), expected: (&str, &str, &str), result: bool,
) -> bool {
    result <==> match observed {
        (Some(name), Some(namespace), Some(uid)) => name@ == expected.0@ && namespace@ == expected.1@ && uid@ == expected.2@,
        _ => false,
    }
}

pub open spec fn snapshot_object_identity_rule(
    observed: (Option<&str>, Option<&str>, Option<&str>), expected: (&str, &str),
    deleting: bool, owned: bool, result: bool,
) -> bool {
    result <==> !deleting && !owned && match observed {
        (Some(namespace), Some(name), Some(uid)) => namespace@ == expected.0@ && name@ == expected.1@ && uid@.len() > 0,
        _ => false,
    }
}

pub open spec fn snapshot_request_matches_rule(
    observed: Option<&str>, expected: &str, same_spec: bool, result: bool,
) -> bool {
    result <==> same_spec && match observed {
        Some(annotation) => annotation@ == expected@,
        None => false,
    }
}

pub open spec fn snapshot_epoch_is_present_rule(epoch: u64, result: bool) -> bool {
    result <==> epoch > 0
}

pub open spec fn snapshot_namespace_matches_rule(actual: &str, expected: &str, result: bool) -> bool {
    result <==> actual@ == expected@
}

pub open spec fn snapshot_source_matches_rule(
    namespace: Option<&str>, uid: Option<&str>, deleting: bool,
    expected_namespace: &str, expected_uid: &str, result: bool,
) -> bool {
    result <==> !deleting && match (namespace, uid) {
        (Some(namespace), Some(uid)) => namespace@ == expected_namespace@ && uid@ == expected_uid@,
        _ => false,
    }
}

pub open spec fn snapshot_ready_evidence_rule(
    ready: bool, creation_time: Option<&str>, content_name: Option<&str>, content_uid: Option<&str>,
    handle: Option<&str>, result: bool,
) -> bool {
    result <==> (ready ==> creation_time.is_some() && content_name.is_some() && content_uid.is_some() && handle.is_some())
}


pub open spec fn snapshot_transition_identity_rule(
    previous_name: &str, name: &str, previous_uid: &str, uid: &str, result: bool,
) -> bool {
    result <==> previous_name@ == name@ && previous_uid@ == uid@
}

pub open spec fn snapshot_content_uid_rule(
    deleting: bool, uid: Option<&str>, result: Result<&str, &str>,
) -> bool {
    if deleting {
        result == Err("native snapshot content is deleting")
    } else {
        match uid {
            Some(uid) if uid@.len() > 0 => result == Ok(uid),
            _ => result == Err("native snapshot content lacks identity"),
        }
    }
}

pub open spec fn snapshot_observation_name_rule(
    name: &str, expected: &str, result: bool,
) -> bool {
    result <==> name@ == expected@
}

pub open spec fn snapshot_content_pair_rule(
    name: Option<&str>, uid: Option<&str>, valid_name: bool, valid_uid: bool, result: bool,
) -> bool {
    result <==> (name.is_none() && uid.is_none())
        || (name.is_some() && uid.is_some() && valid_name && valid_uid)
}

pub open spec fn snapshot_handle_has_content_rule(
    handle: Option<&str>, content: Option<&str>, valid_handle: bool, result: bool,
) -> bool {
    result <==> (handle.is_some() ==> content.is_some() && valid_handle)
}

}
