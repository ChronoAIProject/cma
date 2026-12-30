use crate::enforcement::{guarded_chunk_rule, proxy_header_rule, same_bytes};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn upstream_chunk_plan_rule(
    pending: Seq<u8>, credential: Seq<u8>, ended: bool, plan: UpstreamChunk<'_>,
) -> bool {
    let refused = guarded_chunk_rule(pending, credential, ended, None);
    let zero = guarded_chunk_rule(pending, credential, ended, Some(0));
    &&& ((plan is Refuse) <==> refused)
    &&& ((plan is Finish) <==> (zero && ended))
    &&& ((plan is AwaitMore) <==> (zero && !ended))
    &&& (match plan {
        UpstreamChunk::Emit { prefix, remainder } => {
            let n = prefix@.len() as int;
            &&& 0 < n <= pending.len()
            &&& guarded_chunk_rule(pending, credential, ended, Some(prefix@.len() as usize))
            &&& prefix@ == pending.take(n)
            &&& remainder@ == pending.skip(n)
        },
        _ => true,
    })
}

pub open spec fn upstream_request_header_rule(
    name: Option<&[u8]>, plan: UpstreamRequestHeader<'_>,
) -> bool {
    if let Some(name) = name {
        let filtered = exists|response: bool| proxy_header_rule(name@, (true, response));
        let authority = same_bytes(name@, "x-cma-github-source-authority".spec_bytes());
        &&& (plan is Copy ==> !filtered)
        &&& (plan is Copy ==> !authority)
        &&& (!filtered && !authority ==> plan is Copy)
        &&& (plan is Omit ==> filtered || authority)
        &&& !(plan is FinalEncoding)
    } else {
        match plan {
            UpstreamRequestHeader::FinalEncoding { name, value } => name@ == "accept-encoding"@ && value@ == "identity"@,
            _ => false,
        }
    }
}

pub open spec fn upstream_response_header_rule(name: Seq<u8>, keep: bool) -> bool {
    let filtered = exists|request: bool| proxy_header_rule(name, (request, true));
    &&& (keep ==> !filtered)
    &&& (keep ==> !same_bytes(name, b"content-length"@))
    &&& (!filtered && !same_bytes(name, b"content-length"@) ==> keep)
}

}
