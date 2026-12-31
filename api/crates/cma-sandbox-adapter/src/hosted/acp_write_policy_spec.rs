verus! {

pub open spec fn acp_write_route_rule<Policy>(
    retired: bool, admitted: Option<&Policy>, result: AcpWriteRoute,
) -> bool {
    match result {
        AcpWriteRoute::Retired => retired,
        AcpWriteRoute::Admitted => !retired && admitted is Some,
        AcpWriteRoute::Legacy => !retired && admitted is None,
    }
}

pub open spec fn legacy_acp_frame_capacity_rule(length: usize, result: Option<usize>) -> bool {
    match result {
        Some(capacity) => length <= 4_194_304 && capacity as int == length as int + 1,
        None => length > 4_194_304,
    }
}

pub open spec fn first_acp_retirement_rule(previously_retired: bool, result: bool) -> bool {
    result == !previously_retired
}

pub open spec fn retired_acp_prompt_rule(prompt: bool, result: RetiredAcpWrite) -> bool {
    match result {
        RetiredAcpWrite::PromptNotWritten => prompt,
        RetiredAcpWrite::Unavailable => !prompt,
    }
}

}
