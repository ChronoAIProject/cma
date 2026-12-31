verus! {
    use crate::enforcement::lowercase_hex;

    pub open spec fn transfer_version_rule(version: Version, allowed: bool) -> bool {
        allowed <==> (version is Legacy || version is Indexed)
    }

    pub open spec fn transfer_proof_rule(
        group_key: Seq<u8>, source: Seq<u8>, observation: Seq<u8>, records: u32, allowed: bool,
    ) -> bool {
        allowed <==> 1 <= records <= 65_536
            && lowercase_hex(group_key, 64)
            && lowercase_hex(source, 64)
            && lowercase_hex(observation, 64)
    }
}
