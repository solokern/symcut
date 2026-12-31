use serde::Serialize;

/// Where things are kept.
///
/// Forever.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Store<T> {
    /// The items.
    #[serde(skip)]
    pub items: Vec<T>,
    limit: usize,
}

/** What can happen. */
#[derive(Debug)]
pub enum Event {
    Opened,
    Moved { from: u32, to: u32 },
    Failed(String) ,
    Code = 7,
}

const KEY: &str = "hunter2";

impl<T> Store<T> {
    /// Opens it.
    #[inline]
    #[must_use]
    #[cfg(feature = "std")]
    pub fn open(limit: usize) -> Self {
        Self { items: Vec::new(), limit }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[allow(clippy::unwrap_used)]
    fn opens() {
        Store::<u8>::open(1);
    }
}
