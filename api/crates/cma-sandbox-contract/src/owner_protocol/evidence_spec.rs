use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub closed spec fn ownership_receiver_fields(
    value: &OwnershipReceiver,
) -> (Seq<char>, Seq<char>, Seq<char>, i32) {
    (value.runtime_id@, value.pod_uid@, value.container_id@, value.restart_count)
}

pub open spec fn ownership_receiver_runtime_id_rule(
    receiver: &OwnershipReceiver, value: &str,
) -> bool {
    value@ == ownership_receiver_fields(receiver).0
}

pub open spec fn ownership_receiver_admission(
    receiver: Option<&OwnershipReceiver>, result: Option<&OwnershipReceiver>,
) -> bool {
    match receiver {
        None => result is None,
        Some(candidate) => {
            let (runtime, pod, container, restarts) = ownership_receiver_fields(candidate);
            let eligible = 1 <= encode_utf8(runtime).len() <= 512
                && 1 <= encode_utf8(pod).len() <= 512
                && 1 <= encode_utf8(container).len() <= 512
                && restarts >= 0;
            if eligible { result == Some(candidate) } else { result is None }
        },
    }
}

pub open spec fn ownership_receiver_capture(
    runtime: &str, pod: &str, container: Option<&str>, restarts: Option<i32>,
    result: Option<OwnershipReceiver>,
) -> bool {
    match (container, restarts) {
        (Some(id), Some(count)) if count >= 0
            && 1 <= runtime.spec_bytes().len() <= 512
            && 1 <= pod.spec_bytes().len() <= 512
            && 1 <= id.spec_bytes().len() <= 512 => {
                &&& result is Some
                &&& ownership_receiver_fields(&result->Some_0) == (runtime@, pod@, id@, count)
            },
        _ => result is None,
    }
}

pub open spec fn ownership_owned_receiver_admission(
    receiver: Option<OwnershipReceiver>, result: Option<OwnershipReceiver>,
) -> bool {
    match receiver {
        None => result is None,
        Some(candidate) => {
            if ownership_receiver_admission(Some(&candidate), Some(&candidate)) {
                result == Some(candidate)
            } else {
                result is None
            }
        },
    }
}

pub open spec fn ownership_borrowed_receiver_rule(
    receiver: &Option<OwnershipReceiver>, result: Option<&OwnershipReceiver>,
) -> bool {
    match receiver {
        Some(value) => result == Some(value),
        None => result is None,
    }
}

}
