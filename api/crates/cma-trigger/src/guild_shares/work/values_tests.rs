use super::*;
use serde_json::json;

#[test]
fn what_is_kept_of_a_turn_shows_no_value_and_reads_only_as_it_is_written() {
    let kept = GuildValues {
        required: true,
        taken: Some(json!({"why": "a private reason", "amount": 4.5}).to_string()),
        unfit: 1,
        withheld: false,
    };
    assert_eq!(format!("{kept:?}"), "GuildValues");
    assert!(kept.readable() && GuildValues::default().readable());
    // It reads back as it was written, and a set that was not taken is
    // left out of what is written.
    let written = serde_json::to_value(&kept).unwrap();
    assert_eq!(
        serde_json::from_value::<GuildValues>(written).unwrap(),
        kept
    );
    let none = serde_json::to_value(GuildValues::default()).unwrap();
    assert_eq!(
        none,
        json!({"required": false, "unfit": 0, "withheld": false})
    );
    // A part this version does not know may change what the rest means.
    let later = json!({"required": false, "unfit": 0, "withheld": false, "later": 1});
    assert!(serde_json::from_value::<GuildValues>(later).is_err());

    // A set that was taken is values by name.
    for odd in ["[1]", "\"text\"", "4.5", "null", "{", ""] {
        let odd = GuildValues {
            taken: Some(odd.into()),
            ..kept.clone()
        };
        assert!(!odd.readable());
    }
    // And no more of them than a result holds.
    let most = |bytes: usize| {
        let text = "a".repeat(bytes - "{\"why\":\"\"}".len());
        GuildValues {
            taken: Some(json!({"why": text}).to_string()),
            ..kept.clone()
        }
    };
    assert!(most(MAX_VALUES_BYTES).readable());
    assert!(!most(MAX_VALUES_BYTES + 1).readable());
}
