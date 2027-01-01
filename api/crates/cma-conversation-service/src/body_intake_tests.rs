use super::*;
use futures_util::stream;

// Use the original relay pool and route sizes as explicit boundary fixtures.
const MAX_BUFFERED_BODY_BYTES: usize = 64 * 1024 * 1024;
const REQUEST_BODY_LIMIT_BYTES: usize = 2 * 1024 * 1024;

#[tokio::test]
async fn ordinary_gets_do_not_precharge_the_full_route_or_trust_length_headers() {
    let pool = Arc::new(Semaphore::new(100));
    let mut held = Vec::new();
    for _ in 0..100 {
        let mut get = axum::http::Request::builder()
            .uri("/api/v1/agents/a/files/content")
            .header("content-length", "0")
            .body(Body::from("x"))
            .unwrap();
        let permit = take(&pool, &mut get, REQUEST_BODY_LIMIT_BYTES).unwrap();
        held.push(collect(get.into_body(), permit).await.unwrap());
    }
    assert_eq!(pool.available_permits(), 0);
    let mut empty = axum::extract::Request::new(Body::empty());
    assert_eq!(
        take(&pool, &mut empty, REQUEST_BODY_LIMIT_BYTES)
            .unwrap()
            .num_permits(),
        0
    );
    drop(held);
    let mut unknown = axum::http::Request::builder()
        .header("content-length", "1")
        .body(Body::from_stream(stream::iter([Ok::<_, std::io::Error>(
            "abc",
        )])))
        .unwrap();
    assert!(take(&pool, &mut unknown, REQUEST_BODY_LIMIT_BYTES).is_err());
    assert_eq!(pool.available_permits(), 100);
}

#[tokio::test]
async fn audited_bytes_are_charged_once_and_bound_the_second_collection() {
    let pool = Arc::new(Semaphore::new(2));
    for (body, valid) in [("ab", true), ("abc", false)] {
        let mut request = axum::extract::Request::new(Body::from(body));
        let signed = pool.clone().try_acquire_many_owned(2).unwrap();
        request
            .extensions_mut()
            .insert(VerifiedBodyBudget::new(Arc::new(signed)));
        let permit = take(&pool, &mut request, REQUEST_BODY_LIMIT_BYTES).unwrap();
        assert_eq!(permit.num_permits(), 2);
        assert_eq!(collect(request.into_body(), permit).await.is_ok(), valid);
        assert_eq!(pool.available_permits(), 2);
    }
}

#[tokio::test]
async fn a_hundred_small_interactions_fit_without_changing_the_byte_budget() {
    let pool = Arc::new(Semaphore::new(MAX_BUFFERED_BODY_BYTES));
    let mut requests = Vec::new();
    for i in 0..100 {
        let body = Body::from("{}");
        let permit = reserve(&pool, &body, REQUEST_BODY_LIMIT_BYTES)
            .unwrap_or_else(|_| panic!("exhausted after {i} two-byte requests"));
        requests.push(collect(body, permit).await.unwrap());
    }
    assert_eq!(pool.available_permits(), MAX_BUFFERED_BODY_BYTES - 200);
    drop(requests);
    assert_eq!(pool.available_permits(), MAX_BUFFERED_BODY_BYTES);
}

#[tokio::test]
async fn an_empty_body_needs_no_buffer_space() {
    let pool = Arc::new(Semaphore::new(0));
    let body = Body::empty();
    let permit = reserve(&pool, &body, 0).unwrap();
    let (bytes, permit) = collect(body, permit).await.unwrap();
    assert!(bytes.is_empty());
    assert_eq!(permit.num_permits(), 0);
}

#[tokio::test]
async fn unknown_length_bodies_reserve_the_maximum_until_collected() {
    let pool = Arc::new(Semaphore::new(MAX_BUFFERED_BODY_BYTES));
    let body = Body::from_stream(stream::iter([Ok::<_, std::io::Error>("{}")]));
    let mut held: Vec<_> = (0..MAX_BUFFERED_BODY_BYTES / REQUEST_BODY_LIMIT_BYTES)
        .map(|_| reserve(&pool, &body, REQUEST_BODY_LIMIT_BYTES).unwrap())
        .collect();
    assert!(reserve(&pool, &body, REQUEST_BODY_LIMIT_BYTES).is_err());
    let (bytes, permit) = collect(body, held.pop().unwrap()).await.unwrap();
    assert_eq!(bytes.len(), 2);
    assert_eq!(permit.num_permits(), 2);
    assert_eq!(pool.available_permits(), REQUEST_BODY_LIMIT_BYTES - 2);
}

#[tokio::test]
async fn the_collector_enforces_the_smaller_of_the_permit_and_route_limit() {
    let pool = Arc::new(Semaphore::new(8));
    for (promised, maximum) in [("ab", 8), ("abcdef", 2), ("", 8)] {
        let permit = reserve(&pool, &Body::from(promised), maximum).unwrap();
        let result = collect(Body::from("abc"), permit).await;
        assert_eq!(result.unwrap_err(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(pool.available_permits(), 8);
    }
}

#[tokio::test(start_paused = true)]
async fn stalled_or_cancelled_intake_releases_the_whole_reservation() {
    let pool = Arc::new(Semaphore::new(8));
    let pending = || Body::from_stream(stream::pending::<Result<Bytes, std::io::Error>>());
    let body = pending();
    let permit = reserve(&pool, &body, 8).unwrap();
    let mut read = Box::pin(collect(body, permit));
    assert!(futures_util::poll!(read.as_mut()).is_pending());
    assert_eq!(pool.available_permits(), 0);
    drop(read);
    assert_eq!(pool.available_permits(), 8);
    let body = pending();
    let permit = reserve(&pool, &body, 8).unwrap();
    assert_eq!(
        collect(body, permit).await.unwrap_err(),
        StatusCode::REQUEST_TIMEOUT
    );
    assert_eq!(pool.available_permits(), 8);
}

#[tokio::test]
async fn a_shared_audit_charge_is_never_reused_by_another_request() {
    let pool = Arc::new(Semaphore::new(4));
    let charge =
        VerifiedBodyBudget::new(Arc::new(pool.clone().try_acquire_many_owned(3).unwrap()));
    let mut request = axum::extract::Request::new(Body::from("ab"));
    request.extensions_mut().insert(charge.clone());
    assert!(take(&pool, &mut request, 3).is_err());
    assert_eq!(pool.available_permits(), 1);
    drop(charge);
    let permit = take(&pool, &mut request, 3).unwrap();
    assert_eq!(permit.num_permits(), 2);
    drop(permit);
    assert_eq!(pool.available_permits(), 4);
}

#[tokio::test]
async fn an_oversized_audit_charge_is_released_before_reserving_again() {
    let pool = Arc::new(Semaphore::new(4));
    let mut request = axum::extract::Request::new(Body::from("abc"));
    let held = pool.clone().try_acquire_many_owned(4).unwrap();
    request
        .extensions_mut()
        .insert(VerifiedBodyBudget::new(Arc::new(held)));
    let permit = take(&pool, &mut request, 2).unwrap();
    assert_eq!(permit.num_permits(), 2);
    assert_eq!(pool.available_permits(), 2);
    assert_eq!(
        collect(request.into_body(), permit).await.unwrap_err(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(pool.available_permits(), 4);
}
