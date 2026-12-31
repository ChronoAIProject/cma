use cma_api_rest::{cached_document::CachedDocument, rest::OpenApiCache};
use std::sync::Mutex;

#[test]
fn openapi_cache_warms_full_before_focused() {
    static BUILDS: Mutex<Vec<&str>> = Mutex::new(Vec::new());
    fn full() -> CachedDocument {
        BUILDS.lock().unwrap().push("full");
        CachedDocument::new(&serde_json::json!({"openapi":"3.1.0","paths":{}}))
    }
    fn focused() -> CachedDocument {
        BUILDS.lock().unwrap().push("focused");
        CachedDocument::new(&serde_json::json!({"openapi":"3.1.0","paths":{}}))
    }

    let cache = OpenApiCache::new(full, focused);
    cache.warm();
    cache.warm();
    assert_eq!(*BUILDS.lock().unwrap(), ["full", "focused"]);
}
