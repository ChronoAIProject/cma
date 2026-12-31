use cma_conversation_domain::checkpoint_output::{
    checkpoint_accepted, checkpoint_digest_valid, checkpoint_output_valid, CheckpointOutput,
};

const DIGEST: &str = "0123456789abcdefABCDEF0123456789abcdefABCDEF0123456789abcdefABCD";
const OUTPUT: CheckpointOutput<'static> = CheckpointOutput {
    conversation_id: "native",
    stream_id_valid: true,
    cursor: 1,
    digest: DIGEST,
};

#[test]
fn a_stored_digest_keeps_its_length_and_alphabet() {
    let bytes_agree = |text: &str| text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit());
    assert!(checkpoint_digest_valid(DIGEST));
    for text in ["", &DIGEST[1..], &DIGEST.repeat(2), &format!("{DIGEST}0")] {
        assert!(!checkpoint_digest_valid(text), "{text}");
    }
    // Every scalar of one, two, three and four bytes near an edge, alone and with the text kept at 64 bytes.
    for scalar in (0..0x900).chain(0xfff0..0x10010).filter_map(char::from_u32) {
        for keep in [63, 64 - scalar.len_utf8()] {
            for text in [
                format!("{}{scalar}", &DIGEST[..keep]),
                format!("{scalar}{}", &DIGEST[..keep]),
            ] {
                assert_eq!(checkpoint_digest_valid(&text), bytes_agree(&text), "{text}");
            }
        }
    }
}

#[test]
fn a_stored_output_belongs_to_its_checkpoint() {
    assert!(checkpoint_output_valid("native", None));
    assert!(checkpoint_output_valid("native", Some(OUTPUT)));
    let last = CheckpointOutput {
        cursor: u64::MAX,
        ..OUTPUT
    };
    assert!(checkpoint_output_valid("native", Some(last)));
    for conversation in ["", "Native", "native ", "other"] {
        assert!(!checkpoint_output_valid(conversation, Some(OUTPUT)));
    }
    let edits: [fn(&mut CheckpointOutput<'static>); 4] = [
        |output| output.conversation_id = "other",
        |output| output.stream_id_valid = false,
        |output| output.cursor = 0,
        |output| output.digest = "",
    ];
    for edit in edits {
        let mut changed = OUTPUT;
        edit(&mut changed);
        assert!(
            !checkpoint_output_valid("native", Some(changed)),
            "{changed:?}"
        );
        let encode = || unreachable!("a wrong output is refused before it is encoded");
        assert!(
            !checkpoint_accepted("native", Some(changed), encode),
            "{changed:?}"
        );
    }
}

#[test]
fn a_stored_checkpoint_is_at_most_eight_mebibytes() {
    for output in [None, Some(OUTPUT)] {
        for (bytes, accepted) in [
            (Some(0), true),
            (Some(8 * 1024 * 1024), true),
            (Some(8 * 1024 * 1024 + 1), false),
            (Some(usize::MAX), false),
            (None, false),
        ] {
            let mut encoded = 0;
            let encode = || {
                encoded += 1;
                bytes
            };
            assert_eq!(
                checkpoint_accepted("native", output, encode),
                accepted,
                "{bytes:?}"
            );
            assert_eq!(encoded, 1);
        }
    }
}
