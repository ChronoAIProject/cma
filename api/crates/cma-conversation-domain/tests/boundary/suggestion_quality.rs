use cma_conversation_domain::bounded_scalar_count;
use cma_conversation_domain::suggestion_quality::{
    candidates, suggestion_admitted, suggestion_asks_several, suggestion_evidence_fits,
    suggestion_is_new, suggestion_text_shape, SuggestionClaims,
};
use serde_json::json;

const GOAL: &str = "Compare the 2024 budget with the 2025 budget";
const ANSWER: &str = "The travel budget grew by 12 percent.";

fn kept(text: &str, evidence: &str) -> bool {
    let output = json!({"suggestions": [{"text": text, "evidence": evidence}]}).to_string();
    let kept = candidates(&output, GOAL, ANSWER).unwrap();
    assert!(kept.is_empty() || kept == [text]);
    !kept.is_empty()
}

#[test]
fn responses_are_refused_before_their_suggestions_are_judged() {
    let one = json!({"text": "Which team spent the most?", "evidence": "travel budget"});
    let mut output = json!({"suggestions": [one, one, one]}).to_string();
    assert_eq!(
        candidates(&output, GOAL, ANSWER),
        Some(vec!["Which team spent the most?".to_owned()])
    );
    output.push_str(&" ".repeat(4096 - output.len()));
    assert!(candidates(&output, GOAL, ANSWER).is_some());
    output.push(' ');
    assert_eq!(candidates(&output, GOAL, ANSWER), None);
    let poor = json!({"text": "Continue", "evidence": ""});
    let four = json!({"suggestions": [poor, poor, poor, poor]}).to_string();
    assert_eq!(candidates(&four, GOAL, ANSWER), None);
    assert_eq!(
        candidates(r#"{"suggestions": []}"#, GOAL, ANSWER),
        Some(vec![])
    );
    assert_eq!(candidates("not json", GOAL, ANSWER), None);
    assert_eq!(
        candidates(r#"{"suggestions": [], "extra": 1}"#, GOAL, ANSWER),
        None
    );
}

#[test]
fn evidence_is_quoted_from_the_goal_or_answer_within_its_bounds() {
    assert!(kept("Which team spent the most?", "2024 budget"));
    assert!(kept("Which team spent the most?", "travel budget"));
    assert!(!kept("Which team spent the most?", "Travel budget"));
    assert!(!kept("Which team spent the most?", "bud"));
    assert!(suggestion_evidence_fits("预算增长"));
    assert!(!suggestion_evidence_fits("预算增"));
    assert!(suggestion_evidence_fits(&"a".repeat(240)));
    assert!(!suggestion_evidence_fits(&"a".repeat(241)));
    assert!(!suggestion_evidence_fits(&"预".repeat(81)));
    assert_eq!(bounded_scalar_count("é预a", 5), 3);
    assert_eq!(bounded_scalar_count("é预a", 3), 3);
    assert_eq!(bounded_scalar_count("é预a", 2), 2);
}

#[test]
fn suggestion_text_keeps_its_length_edges_and_controls() {
    for (text, fits) in [
        ("1234567".to_owned(), false),
        ("12345678".to_owned(), true),
        ("预".repeat(180), true),
        ("预".repeat(181), false),
        (" 12345678".to_owned(), false),
        ("12345678\u{3000}".to_owned(), false),
        ("1234\u{85}5678".to_owned(), false),
        ("1234\t5678".to_owned(), false),
        ("1234\u{a0}5678".to_owned(), true),
        (String::new(), false),
    ] {
        assert_eq!(suggestion_text_shape(&text), fits, "{text:?}");
    }
}

#[test]
fn refused_claims_keep_their_original_terms() {
    let evidence = "travel budget";
    for text in [
        "Tell me more?!",
        "Compare travel; then rent",
        "Why travel? Why rent?",
        "Explain travel and then rent",
        "Explain travel and rent",
        "分析差旅预算并给出建议",
        "Save the table as a .csv",
        "Upload the comparison",
        "Why did it grow by 13 percent?",
        "I have a larger budget",
        "我已经看过差旅预算了",
    ] {
        assert!(!kept(text, evidence), "{text:?}");
    }
    for text in [
        "Compare travel and rent",
        "Why did it grow by 12 percent?",
        "Which part of 2025 changed most?",
        "差旅预算为什么增长这么多",
    ] {
        assert!(kept(text, evidence), "{text:?}");
    }
    assert!(!suggestion_asks_several(false, 1, true, true));
    assert!(suggestion_asks_several(false, 1, true, false));
    assert!(suggestion_asks_several(false, 2, false, true));
    assert!(suggestion_asks_several(true, 0, false, true));
}

#[test]
fn admitted_suggestions_keep_order_and_drop_repeats() {
    let suggestion = |text: &str| json!({"text": text, "evidence": "travel budget"});
    let output = json!({"suggestions": [
        suggestion("Which team spent the most?"),
        suggestion("which team, spent the MOST"),
        suggestion("Why did travel grow?"),
    ]})
    .to_string();
    assert_eq!(
        candidates(&output, GOAL, ANSWER).unwrap(),
        ["Which team spent the most?", "Why did travel grow?"]
    );
    let refused_first = json!({"suggestions": [
        suggestion("Which team spent the most? "),
        suggestion("Which team spent the most?"),
    ]})
    .to_string();
    assert_eq!(
        candidates(&refused_first, GOAL, ANSWER).unwrap(),
        ["Which team spent the most?"]
    );
    assert!(suggestion_is_new("a", &["b".to_owned()]));
    assert!(!suggestion_is_new("b", &["a".to_owned(), "b".to_owned()]));
}

#[test]
fn every_claim_alone_refuses_a_grounded_suggestion() {
    let clear = SuggestionClaims {
        generic: false,
        several: false,
        resource: false,
        unsupported_number: false,
        personal: false,
    };
    assert!(suggestion_admitted(true, true, clear));
    assert!(!suggestion_admitted(false, true, clear));
    assert!(!suggestion_admitted(true, false, clear));
    for claims in [
        SuggestionClaims {
            generic: true,
            ..clear
        },
        SuggestionClaims {
            several: true,
            ..clear
        },
        SuggestionClaims {
            resource: true,
            ..clear
        },
        SuggestionClaims {
            unsupported_number: true,
            ..clear
        },
        SuggestionClaims {
            personal: true,
            ..clear
        },
    ] {
        assert!(!suggestion_admitted(true, true, claims));
    }
}
