//! Lane holds for a configured runtime pin that must not serve new work.

/// Images held from new allocation. Only the retired fixed-pin warm pool
/// startup recorded holds; Warm Pool v2 records none, so every reader sees an
/// empty hold set until these checks are removed.
#[derive(Default)]
pub(crate) struct DefaultPoolHolds(std::sync::RwLock<[Option<String>; 2]>);

impl DefaultPoolHolds {
    pub(crate) fn lane(&self, machine: bool) -> bool {
        self.0.read().expect("default pool holds")[usize::from(machine)].is_some()
    }

    pub(crate) fn image(&self, image: &str) -> bool {
        self.0
            .read()
            .expect("default pool holds")
            .iter()
            .flatten()
            .any(|held| held == image)
    }
}
