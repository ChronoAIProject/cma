verus! {

pub open spec fn label_segment(bytes: Seq<u8>, lo: int, hi: int) -> bool {
    0 <= lo <= hi <= bytes.len()
        && (lo == 0 || bytes[lo - 1] == b'.')
        && (hi == bytes.len() || bytes[hi] == b'.')
        && (forall|position: int| lo <= position < hi ==> (#[trigger] bytes[position]) != b'.')
}

pub open spec fn subdomain_rule(bytes: Seq<u8>, accepted: bool) -> bool {
    accepted == (bytes.len() <= 253
        && (forall|lo: int, hi: int| #[trigger] label_segment(bytes, lo, hi)
            ==> super::home_backup::dns_label_rule(bytes.subrange(lo, hi), true)))
}

}
