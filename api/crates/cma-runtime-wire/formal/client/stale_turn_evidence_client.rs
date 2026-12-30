mod stale_turn_evidence_client {
    use cma_runtime_wire::{
        stale_turn::{ascii_hex_has_width, durable_output_agrees, stream_evidence_matches, stream_parser_ready, valid_stream_with, SealedOutput},
        RuntimeOutputSource,
    };
    use vstd::prelude::*;

    verus! {

    pub fn check_stale_stream(width: usize, parsed: bool) {
        let accepted = stream_evidence_matches(width, parsed);
        assert(accepted == (width == 36 && parsed)); // checks stale_stream_observation with check_stale_stream in stale_turn_evidence::stale_turn_stream_and_boot_keep_exact_wire_grammar
        let valid_sample = stream_evidence_matches(36, true);
        let failed_parse = stream_evidence_matches(36, false);
        let wrong_width = stream_evidence_matches(35, true);
        assert(valid_sample && !failed_parse && !wrong_width);
    }

    pub fn check_stale_hex(bytes: &[u8], width: usize) {
        let accepted = ascii_hex_has_width(bytes, width);
        let ghost bad_byte = exists |i: int| 0 <= i < bytes@.len() && {
            let byte = #[trigger] bytes@[i];
            !(b'0' <= byte <= b'9' || b'A' <= byte <= b'F' || b'a' <= byte <= b'f')
        };
        assert(accepted == (!bad_byte && bytes@.len() == width)); // checks stale_hex_width with check_stale_hex in stale_turn_evidence::stale_turn_stream_and_boot_keep_exact_wire_grammar
        let uppercase = [b'A'];
        let lowercase = [b'f'];
        let beyond_hex = [b'g'];
        let upper = ascii_hex_has_width(&uppercase, 1);
        let lower = ascii_hex_has_width(&lowercase, 1);
        let bad_alphabet = ascii_hex_has_width(&beyond_hex, 1);
        let wrong_width = ascii_hex_has_width(&uppercase, 2);
        assert(beyond_hex@[0] == b'g');
        assert(upper && lower && !bad_alphabet && !wrong_width);
    }

    pub fn check_stale_output(output: &SealedOutput, durable: Option<&RuntimeOutputSource>) {
        let accepted = durable_output_agrees(output, durable);
        let ghost expected = match (output, durable) {
            (SealedOutput::Empty { .. }, seen) => seen.is_none(),
            (SealedOutput::Through { source }, Some(seen)) =>
                source.cursor == seen.cursor && source.stream_id@ == seen.stream_id@
                    && source.native_conversation_id@ == seen.native_conversation_id@
                    && source.payload_sha256@ == seen.payload_sha256@,
            _ => false,
        };
        assert(accepted == expected); // checks stale_durable_output with check_stale_output in stale_turn_evidence::durable_output_requires_exact_presence_and_fields

        let empty = SealedOutput::Empty { stream_id: "stream".to_owned() };
        let source = RuntimeOutputSource {
            stream_id: "stream".to_owned(), cursor: 7,
            native_conversation_id: "conversation".to_owned(), payload_sha256: "digest".to_owned(),
        };
        let matches_absence = durable_output_agrees(&empty, None);
        let refuses_presence = durable_output_agrees(&empty, Some(&source));
        assert(matches_absence && !refuses_presence);
    }


    pub fn check_observed_uuid<'a, P: Fn(&'a String) -> bool>(value: &'a String, parse: P)
        requires stream_parser_ready(value, parse),
    {
        let accepted = valid_stream_with(value, parse);
        let ghost width = vstd::utf8::encode_utf8(value@).len();
        assert(if width == 36 { parse.ensures((value,), accepted) } else { !accepted }); // checks observed_stream_valid with check_observed_uuid in stale_turn_evidence::stale_turn_stream_and_boot_keep_exact_wire_grammar
    }

    }
}
