use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn image_digest_prefix() -> Seq<u8> {
    seq![b's', b'h', b'a', b'2', b'5', b'6', b':']
}

pub open spec fn image_digest_entry_rule(bytes: Seq<u8>) -> bool {
    &&& bytes.len() == 71
    &&& bytes.take(7) =~= image_digest_prefix()
    &&& forall |i: int| 7 <= i < bytes.len() ==> {
        let byte = #[trigger] bytes[i];
        b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
    }
}

}
