verus! {

pub open spec fn ownership_reply_chunk_rule(retained: usize, incoming: usize, fits: bool) -> bool {
    fits <==> incoming == 0 || retained as int + incoming as int <= 4096
}

pub open spec fn ownership_reply_success_rule(status: u16, success: bool) -> bool {
    success <==> 200 <= status < 300
}

pub open spec fn sandbox_ownership_response_rule(path: &str, watermark: &str, status: u16, route: SandboxOwnershipResponse) -> bool {
    let successful = 200 <= status < 300;
    let missing_watermark = status == 404 && path@ == watermark@;
    match route {
        SandboxOwnershipResponse::Accept => successful,
        SandboxOwnershipResponse::WatermarkUnavailable => missing_watermark,
        SandboxOwnershipResponse::Refuse => !successful && !missing_watermark,
    }
}

pub open spec fn committed_receiver_identity_rule(observed: CommittedReceiverIdentity, committed: CommittedReceiverIdentity, exact: bool) -> bool {
    exact <==> (observed.sandbox@, observed.generation, observed.home@, observed.boot@)
        == (committed.sandbox@, committed.generation, committed.home@, committed.boot@)
}

}
