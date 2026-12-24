//! Definitions that move to `cma-auth`.

pub(in crate::connections) enum CacheUpdate<'a, T> {
    Replace(&'a T),
    Clear,
    Keep,
}
