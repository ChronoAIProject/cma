//! Preserve shared ingress ownership when converting a source to a Hosted trait object.

#[macro_export]
macro_rules! erase_shared_ingress_source {
    ($shared:ident, $($source:path),+ $(,)?) => {
        $(
            impl<T: $source + 'static> From<$shared<T>> for $shared<dyn $source> {
                // formal: no decision — Coerce the shared value while carrying its original storage.
                fn from(source: $shared<T>) -> Self {
                    Self {
                        value: source.value,
                        storage: source.storage,
                    }
                }
            }
        )+
    };
}
