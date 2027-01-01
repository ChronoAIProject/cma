use crate::outbox_claim_metadata::claim_control_scalar;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn lifecycle_text_id_rule(value: &str, service: bool, result: bool) -> bool {
    let text = value@;
    let nonblank = exists|i: int| 0 <= i < text.len() && !(#[trigger] text[i]).is_whitespace();
    let control = exists|i: int| 0 <= i < text.len()
        && claim_control_scalar(#[trigger] text[i]);
    result <==> (value.spec_bytes().len() <= 256 && nonblank && (!service || !control))
}

pub open spec fn valid_service_text(service: &str) -> bool {
    lifecycle_text_id_rule(service, true, true)
}

pub open spec fn service_present(selected: Seq<&str>, service: &str) -> bool {
    exists|j: int| 0 <= j < selected.len() && (#[trigger] selected[j])@ == service@
}

pub open spec fn lifecycle_service_present_rule(selected: &[&str], service: &str, result: bool) -> bool {
    result <==> service_present(selected@, service)
}

pub open spec fn lifecycle_service_prefix<'a>(
    legacy: bool, baseline: Seq<&'a str>, requested: Seq<&'a str>, length: nat,
) -> Seq<&'a str>
    decreases length
{
    if length == 0 {
        if legacy { Seq::empty() } else { baseline }
    } else {
        let previous = lifecycle_service_prefix(legacy, baseline, requested, (length - 1) as nat);
        let service = requested[(length - 1) as int];
        if !legacy && service_present(previous, service) { previous }
        else { previous.push(service) }
    }
}

pub open spec fn lifecycle_services_rule(
    behavior: SetupBehavior, baseline: &[&str], requested: &[&str],
    result: Result<Vec<&str>, LifecycleServiceError>,
) -> bool {
    let legacy = behavior is Legacy;
    let bounded = requested@.len() <= 64;
    let valid = forall|i: int| 0 <= i < requested@.len() ==> valid_service_text(#[trigger] requested@[i]);
    match result {
        Err(LifecycleServiceError::Limit) => !bounded,
        Err(LifecycleServiceError::Invalid) => bounded && !valid,
        Ok(services) => bounded && valid
            && services@ == lifecycle_service_prefix(legacy, baseline@, requested@, requested@.len()),
    }
}

}
