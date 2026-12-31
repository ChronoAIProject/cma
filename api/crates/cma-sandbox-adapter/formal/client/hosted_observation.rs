use cma_sandbox_adapter::hosted_observation_policy::*;
use vstd::prelude::*;

verus! {

fn check_hosted_observation_update() {
    let usage = hosted_observation_update(Some("usage_update"));
    assert(usage); // checks hosted_observation_update_rule with check_hosted_observation_update in hosted_observation::observations_check_the_actual_provider_extension
    let missing = hosted_observation_update(None);
    assert(!missing);
}

fn check_hosted_observation_frame(update: &u8) {
    let exact = hosted_observation_frame(Some("session/update"), Some(""), Some(update));
    assert(exact == Some(update)); // checks hosted_observation_frame_rule with check_hosted_observation_frame in hosted_observation::retained_frame_uses_the_original_session_update
    let absent = hosted_observation_frame(Some("session/update"), None, Some(update));
    assert(absent is None);
    let invalid = hosted_observation_frame(None, Some(""), Some(update));
    assert(invalid is None);
}

fn check_hosted_observation_fields<M, U>(metadata: Option<M>, usage: Option<U>) {
    let fields = hosted_observation_fields(metadata, usage);
    assert(match fields {
        ObservationFields::Usage(value) => metadata is None && usage == Some(value),
        _ => true,
    });
    let exact = hosted_observation_fields(Some(3u8), Some(4u8));
    assert(matches!(exact, ObservationFields::Metadata(3))); // checks hosted_observation_fields_rule with check_hosted_observation_fields in hosted_observation::observations_check_the_actual_provider_extension
}

fn check_hosted_observation_source() {
    let provider = hosted_observation_source(Some("provider_title"));
    assert(matches!(provider, Some(DescriptionSource::ProviderTitle))); // checks hosted_observation_source_rule with check_hosted_observation_source in hosted_observation::observations_check_the_actual_provider_extension
    let prompt = hosted_observation_source(Some("prompt_preview"));
    assert(matches!(prompt, Some(DescriptionSource::PromptPreview)));
    let absent = hosted_observation_source(None);
    assert(absent is None);
}

fn check_hosted_observation_description_input() {
    let current = hosted_observation_description_input(Some("entered"), Some("current"));
    assert(current == Some(("entered", true))); // checks hosted_observation_description_input_rule with check_hosted_observation_description_input in hosted_observation::observations_check_the_actual_provider_extension
    let first = hosted_observation_description_input(Some("entered"), Some("first"));
    assert(first == Some(("entered", false)));
    let absent = hosted_observation_description_input(Some("entered"), None);
    assert(absent is None);
}

fn check_hosted_observation_storage(base: usize, lengths: (usize, usize, usize)) {
    let bytes = hosted_observation_storage(base, lengths);
    assert(bytes is Some ==> bytes->Some_0 as int == base as int + lengths.0 as int + lengths.1 as int + lengths.2 as int);
    let zero = hosted_observation_storage(usize::MAX, (0, 0, 0));
    assert(zero == Some(usize::MAX)); // checks hosted_observation_storage_rule with check_hosted_observation_storage in hosted_observation::retained_observation_counts_every_retained_string
    let overflow = hosted_observation_storage(usize::MAX, (0, 0, 1));
    assert(overflow is None);
}

fn check_hosted_observation_usage() {
    let exact = hosted_observation_usage(Some("turn"), (Some(1), Some(2), Some(3), Some(4), Some(5)));
    assert(exact is Some); // checks hosted_observation_usage_rule with check_hosted_observation_usage in hosted_observation::observations_check_the_actual_provider_extension
    assert(match exact {
        Some(usage) => usage.turn@ == "turn"@ && usage.input == 1 && usage.output == 2 && usage.last_input == 3 && usage.last_output == 4 && usage.context_used == 5,
        None => false,
    });
    let absent = hosted_observation_usage(Some("turn"), (Some(1), Some(2), Some(3), Some(4), None));
    assert(absent is None);
}

}
