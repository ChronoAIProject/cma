verus! {

pub open spec fn native_pvc_text(observed: Option<&str>, expected: &str) -> bool {
    match observed {
        Some(value) => value@ == expected@,
        None => false,
    }
}

pub open spec fn native_pvc_namespace_rule(
    native: bool, namespace: Option<&str>, expected: &str, result: bool,
) -> bool {
    result <==> native && native_pvc_text(namespace, expected)
}

pub open spec fn native_pvc_identity_rule(
    observed: (&str, Option<&str>, Option<&str>), expected: (&str, &str),
    deleting: bool, result: bool,
) -> bool {
    let versioned = match observed.2 {
        Some(value) => value@.len() > 0,
        None => false,
    };
    result <==> !deleting && versioned && observed.0@ == expected.0@
        && native_pvc_text(observed.1, expected.1)
}

pub open spec fn native_pvc_storage_rule(
    shape: (bool, bool, Option<&str>, bool), references: (bool, bool, bool, bool),
    result: bool,
) -> bool {
    let filesystem = match shape.2 {
        None => true,
        Some(mode) => mode@ == "Filesystem"@,
    };
    result <==> shape.0 && shape.1 && shape.3 && filesystem
        && !(references.0 || references.1 || references.2 || references.3)
}

pub open spec fn native_pvc_owner_rule(
    observed: (usize, Option<(&str, &str, &str, &str, Option<bool>)>),
    member: Option<&str>, uid: &str, result: bool,
) -> bool {
    result <==> observed.0 == 1 && match observed.1 {
        Some((api, kind, name, owner_uid, controller)) => {
            api@ == "agents.x-k8s.io/v1beta1"@ && kind@ == "Sandbox"@
                && native_pvc_text(member, name) && owner_uid@ == uid@
                && controller == Some(true)
        }
        None => false,
    }
}

pub open spec fn native_pvc_binding_rule(
    labels: (bool, bool), owner: bool, result: bool,
) -> bool {
    result <==> (labels.0 && labels.1) && owner
}

pub open spec fn native_pvc_storage_identity_rule(
    identity: bool, storage: bool, result: bool,
) -> bool {
    result <==> identity && storage
}

pub open spec fn native_pvc_controller_reference_rule(
    api: &str, kind: &str, role: Option<bool>, result: bool,
) -> bool {
    result <==> role == Some(true) && api@ == "agents.x-k8s.io/v1beta1"@ && kind@ == "Sandbox"@
}

pub open spec fn native_pvc_controller_at(owner: (&str, &str, Option<bool>)) -> bool {
    owner.0@ == "agents.x-k8s.io/v1beta1"@ && owner.1@ == "Sandbox"@ && owner.2 == Some(true)
}

pub open spec fn native_pvc_no_controller_before(
    owners: Seq<(&str, &str, Option<bool>)>, end: int,
) -> bool {
    forall|index: int| 0 <= index < end
        ==> !native_pvc_controller_at(#[trigger] owners[index])
}

pub open spec fn native_pvc_first_controller_rule(
    owners: Seq<(&str, &str, Option<bool>)>, result: Option<usize>,
) -> bool {
    match result {
        Some(index) => index < owners.len() && native_pvc_controller_at(owners[index as int])
            && native_pvc_no_controller_before(owners, index as int),
        None => native_pvc_no_controller_before(owners, owners.len() as int),
    }
}

pub open spec fn native_pvc_owner_uid_rule(
    observed: Option<&str>, recorded: &str, result: bool,
) -> bool {
    result <==> native_pvc_text(observed, recorded)
}

}
