use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn deliverable_route_rule(
    failed: bool,
    server: Option<&str>,
    tool: Option<&str>,
    selected: bool,
) -> bool {
    selected <==> failed
        && server.is_some() && server.unwrap()@ == "cma_access"@
        && tool.is_some() && tool.unwrap()@ == "describe_deliverable"@
}

pub open spec fn deliverable_disposition_rule(
    failed: bool,
    server: Option<&str>,
    tool: Option<&str>,
    transport_error: bool,
    code: Option<&str>,
    retryable: Option<bool>,
    disposition: Option<DeliverableDisposition<'_>>,
) -> bool {
    let admitted = code.is_some() && retryable.is_some() && !deliverable_guidance_rule(code.unwrap(), retryable.unwrap(), None);
    &&& (disposition.is_some() <==> deliverable_route_rule(failed, server, tool, true))
    &&& (disposition.is_some() ==> {
        let disposition = disposition.unwrap();
        &&& (disposition is Transport <==> transport_error)
        &&& (disposition is Unavailable <==> !transport_error && !admitted)
        &&& (match disposition {
            DeliverableDisposition::Business { code: carried, retryable: retry, guidance } =>
                code.is_some() && retryable.is_some()
                    && carried@ == code.unwrap()@
                    && retry == retryable.unwrap()
                    && deliverable_guidance_rule(code.unwrap(), retryable.unwrap(), Some(guidance)),
            _ => true,
        })
    })
}

pub open spec fn deliverable_guidance_rule(code: &str, retryable: bool, guide: Option<&str>) -> bool {
    let code = code@;
    &&& (guide.is_some() <==>
        (!retryable && {
            ||| code == "invalid_resource"@
            ||| code == "not_accessible"@
            ||| code == "too_large"@
            ||| code == "resource_changed"@
            ||| code == "runtime_unsupported"@
            ||| code == "verification_unavailable"@
            ||| code == "verification_failed"@
        }) || (retryable && {
            ||| code == "runtime_not_ready"@
            ||| code == "runtime_unavailable"@
            ||| code == "runtime_busy"@
            ||| code == "verification_unavailable"@
        }))
    &&& (guide.is_some() ==> {
        let text = guide.unwrap()@;
        &&& (code == "invalid_resource"@ ==> text == "Check the resource kind and exact path or artifact ID."@)
        &&& (code == "not_accessible"@ ==> text == "Check the exact resource and the current Agent authority."@)
        &&& (code == "too_large"@ ==> text == "Produce a smaller file and verify its exact path."@)
        &&& (code == "resource_changed"@ ==> text == "Wait until the resource is stable, then verify it again."@)
        &&& (code == "runtime_not_ready"@ ==> text == "Wait until this Agent's runtime is ready before retrying."@)
        &&& ((code == "runtime_unavailable"@ || code == "runtime_busy"@ || (code == "verification_unavailable"@ && retryable))
            ==> text == "Wait before retrying the same resource with current authority."@)
        &&& (code == "runtime_unsupported"@ ==> text == "Use a runtime that supports the required file operation."@)
        &&& ((code == "verification_unavailable"@ && !retryable)
            ==> text == "Check service availability and configuration before trying again."@)
        &&& (code == "verification_failed"@ ==> text == "Use the error code when contacting support."@)
    })
}

}
