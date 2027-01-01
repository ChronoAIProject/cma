use authority_rules::{binding_preparation_current_rule, binding_preparation_window_rule};
use validation::{binding_digest_shape, binding_identifier};

verus! {

pub open spec fn preparation_intent_valid(intent: &PreparationIntentInput) -> bool {
    &&& intent.version == 1
    &&& preparation_id_rule(intent.admission_id, true)
    &&& preparation_id_rule(intent.target_id, true)
    &&& binding_identifier(intent.binding_id, 1)
    &&& preparation_id_rule(intent.owner, true)
    &&& preparation_id_rule(intent.manager, true)
    &&& intent.generation > 0
    &&& intent.binding_revision > 0
    &&& binding_digest_shape(intent.request_hash, true)
    &&& binding_digest_shape(intent.binding_digest, true)
    &&& binding_digest_shape(intent.sandbox_digest, true)
    &&& binding_digest_shape(intent.workspace_digest, true)
    &&& binding_preparation_window_rule(intent.admitted_at, intent.expires_at, true)
}

pub open spec fn preparation_intent_rule(
    intent: &PreparationIntentInput, now: Option<i64>, result: Result<(), CoreError>,
) -> bool {
    let valid = preparation_intent_valid(intent);
    let current = match now {
        Some(now) => binding_preparation_current_rule(intent.admitted_at, intent.expires_at, now, true),
        None => true,
    };
    match result {
        Ok(()) => valid && current,
        Err(CoreError::InvalidRequest(message)) => !valid
            && message@ == "invalid binding preparation proof"@,
        Err(CoreError::InvalidState(message)) => valid && !current
            && message@ == "binding preparation authority changed or is not terminal"@,
        _ => false,
    }
}

}
