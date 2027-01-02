use cma_conversation_service::observation_query_policy::observation_unique_query_index;

#[test]
fn only_the_sole_exact_decoded_query_key_is_selected() {
    assert_eq!(observation_unique_query_index(&["follow", "Thread_id", "thread_id"], "thread_id"), Some(2));
    assert_eq!(observation_unique_query_index(&["thread_id", "follow"], "thread_id"), Some(0));
    assert_eq!(observation_unique_query_index(&["thread_id", "follow", "thread_id"], "thread_id"), None);
    assert_eq!(observation_unique_query_index(&["Thread_id", "follow"], "thread_id"), None);
    assert_eq!(observation_unique_query_index(&[], "thread_id"), None);
}

#[test]
fn observation_relay_keeps_values_from_the_original_unique_decoded_pair() {
    use axum::body::Body;
    use axum::extract::Request;
    use cma_conversation_service::{observation_control::finite_agui_replay, relay_observation::agent};

    let request = |query: &str| Request::builder()
        .method("GET")
        .uri(format!("/api/v1/agui/events?{query}"))
        .body(Body::empty()).unwrap();

    let original = request("thread=wrong&%74hread_id=agt-right&other=other&%66ollow=false");
    assert_eq!(agent(&original, &[]).unwrap().as_str(), "agt-right");
    assert!(finite_agui_replay(&original));

    let duplicate = request("thread_id=agt-right&follow=false&%74hread_id=agt-other&%66ollow=false");
    assert!(agent(&duplicate, &[]).is_err());
    assert!(!finite_agui_replay(&duplicate));
    assert!(!finite_agui_replay(&request("Follow=false&follow=true")));
}
