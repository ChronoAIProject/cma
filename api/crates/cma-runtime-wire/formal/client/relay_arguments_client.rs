mod relay_arguments_client {
    use cma_runtime_wire::runtime_control_relay::{
        legacy_script_allowed, relay_arguments, relay_digest_ready, relay_matches_with, RelayArguments,
    };
    use vstd::prelude::*;

    verus! {

    pub fn check_relay_arguments(bytes: &[u8]) {
        let parsed = relay_arguments(bytes);
        let ghost native = b"/usr/local/bin/layer4-runtime\0--relay\x009090\0"@;
        let ghost prefix = b"/usr/bin/python3\0-I\0-u\0-c\0"@;
        let ghost malformed = bytes@.len() <= prefix.len() || bytes@.last() != 0
            || bytes@.take(prefix.len() as int) != prefix
            || (exists |i: int| prefix.len() <= i < bytes@.len() - 1 && #[trigger] bytes@[i] == 0);
        proof! {
            if let RelayArguments::Legacy(script) = &parsed {
                assert(bytes@.take(prefix.len() as int) =~= prefix);
                assert((*script)@ =~= bytes@.subrange(prefix.len() as int, bytes@.len() - 1));
                assert(bytes@ =~= prefix + (*script)@ + seq![0u8]);
            }
        }
        let ghost observed = match parsed {
            RelayArguments::Native => bytes@ == native,
            RelayArguments::Legacy(script) => !malformed && bytes@ == prefix + script@ + seq![0u8],
            RelayArguments::Rejected => bytes@ != native && malformed,
        };
        assert(observed); // checks relay_arguments_rule with check_relay_arguments in relay::relay_keeps_exact_argument_framing
    }

    pub fn check_legacy_script(script: &[u8], current: &[u8], digest: Option<&[u8; 32]>) {
        let old_a = [
            0x50u8, 0xb1, 0xc2, 0x36, 0x01, 0x00, 0x50, 0xec, 0x95, 0x7e, 0xce, 0xc7, 0xce, 0x6b, 0x52,
            0xcc, 0x79, 0xed, 0xb5, 0x8e, 0x2e, 0xaa, 0xfe, 0xfd, 0x3d, 0xa7, 0xb9, 0x04, 0x3b, 0x21,
            0x30, 0x32,
        ];
        let old_b = [
            0xe5u8, 0x95, 0x83, 0x5b, 0x63, 0x14, 0xff, 0x07, 0x70, 0xfd, 0xf9, 0x78, 0x17, 0xd6, 0x92,
            0x02, 0x95, 0xea, 0x38, 0x4a, 0x5a, 0xc3, 0xbf, 0xdd, 0x04, 0x76, 0xb9, 0x0c, 0x81, 0xb7,
            0x9a, 0x4f,
        ];
        let accepted = legacy_script_allowed(script, current, digest);
        let ghost observed = accepted == (script@ == current@ || match digest {
            Some(digest) => digest@ == old_a@ || digest@ == old_b@,
            None => false,
        });
        assert(observed); // checks legacy_relay_rule with check_legacy_script in relay::relay_keeps_exact_argument_framing

        let script = [b's'];
        let current = [b'c'];
        let exact = legacy_script_allowed(&current, &current, None);
        let retained = legacy_script_allowed(&script, &current, Some(&old_b));
        let absent = legacy_script_allowed(&script, &current, None);
        assert(exact && retained && !absent);
    }


    pub fn check_relay_wrapper<'a, F: FnOnce(&'a [u8]) -> [u8; 32]>(bytes: &'a [u8], hash: F)
        requires relay_digest_ready(bytes, hash),
    {
        let accepted = relay_matches_with(bytes, hash);
        let ghost prefix = b"/usr/bin/python3\0-I\0-u\0-c\0"@;
        let ghost native = b"/usr/local/bin/layer4-runtime\0--relay\x009090\0"@;
        assert(bytes@ == native ==> accepted); // checks relay_command_admission with check_relay_wrapper in relay::relay_keeps_exact_argument_framing
        assert(bytes@ != native && bytes@.len() <= prefix.len() ==> !accepted);
    }

    }
}
