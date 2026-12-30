use cma_conversation_domain::suggestion_quality::{
    candidates, suggestion_count_fits, suggestion_output_fits,
};

#[test]
fn suggestion_output_uses_the_utf8_byte_limit() {
    let at_limit = "é".repeat(2048);
    assert!(suggestion_output_fits(&at_limit));
    assert!(!suggestion_output_fits(&(at_limit + "x")));

    let empty = r#"{"suggestions":[]}"#;
    let exact = format!("{empty}{}", " ".repeat(4096 - empty.len()));
    assert_eq!(candidates(&exact, "", ""), Some(vec![]));
    assert_eq!(candidates(&(exact + " "), "", ""), None);
}

#[test]
fn suggestion_decoder_limits_count_before_filtering() {
    assert!(suggestion_count_fits(0));
    assert!(suggestion_count_fits(3));
    assert!(!suggestion_count_fits(4));
    let rows = [
        r#"{"text":"Explain those units","evidence":"units"}"#,
        r#"{"text":"Explain those units!","evidence":"units"}"#,
        r#"{"text":"Describe the scale","evidence":"scale"}"#,
        r#"{"text":"tell me more","evidence":"units"}"#,
    ];
    let wrap = |rows: &[&str]| format!(r#"{{"suggestions":[{}]}}"#, rows.join(","));
    assert_eq!(
        candidates(&wrap(&rows[..3]), "Find the units", "Describe the scale"),
        Some(vec![
            "Explain those units".into(),
            "Describe the scale".into()
        ])
    );
    assert_eq!(
        candidates(&wrap(&rows), "Find the units", "Describe the scale"),
        None
    );
}
