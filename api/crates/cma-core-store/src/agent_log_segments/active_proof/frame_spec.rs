verus! {

pub open spec fn unsigned_frame_value(revision: i64) -> int {
    if revision >= 0 { revision as int } else { (revision as int) + 18_446_744_073_709_551_616 }
}

pub open spec fn certificate_domain() -> Seq<u8> {
    seq![99u8,109u8,97u8,46u8,97u8,103u8,101u8,110u8,116u8,45u8,
        108u8,111u8,103u8,46u8,97u8,99u8,116u8,105u8,118u8,101u8,45u8,112u8,
        114u8,111u8,111u8,102u8,46u8,118u8,49u8,0u8]
}

pub open spec fn frame_integer(bytes: Seq<u8>) -> int
    recommends bytes.len() == 8,
{
    (bytes[0] as int) * 72_057_594_037_927_936
        + (bytes[1] as int) * 281_474_976_710_656
        + (bytes[2] as int) * 1_099_511_627_776
        + (bytes[3] as int) * 4_294_967_296
        + (bytes[4] as int) * 16_777_216
        + (bytes[5] as int) * 65_536
        + (bytes[6] as int) * 256
        + (bytes[7] as int)
}

pub open spec fn active_certificate_frame_rule(
    head: Seq<u8>, revision: i64, leaves: Seq<u8>, result: ChecksumFrame<'_>,
) -> bool {
    &&& result.domain@ == certificate_domain()
    &&& result.encoded_head@ == head
    &&& result.leaves@ == leaves
    &&& frame_integer(result.signed_revision@) == unsigned_frame_value(revision)
}

}
