verus! {

pub open spec fn link_stamp_match_rule(current: LinkStamp, expected: LinkStamp, matches: bool) -> bool {
    !matches <==> current.runtime_epoch != expected.runtime_epoch
        || current.slot_epoch != expected.slot_epoch
        || (current.attachment is Some && current.attachment != expected.attachment)
}

pub open spec fn mutation_link_precedes_rule(domain: Option<AttachmentDomain>, fence: u64, origin: u64, older: bool) -> bool {
    older <==> domain == Some(AttachmentDomain::Agent) && fence < origin
}

}
