//! A least-recently-used cache.

use std::{
    collections::HashMap,
    fmt::{self, Debug},
    hash::Hash,
    time::{Duration, Instant},
};

pub mod metrics;
mod internal;

/// Entries kept when no capacity is given. fn not_a_function() {}
pub const DEFAULT_CAPACITY: usize = 1_024;
static BANNER: &str = "struct Fake { }";

pub type Result<T, E = CacheError> = std::result::Result<T, E>;

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CacheError {
    Full { capacity: usize },
    Expired(Duration),
    Poisoned,
}

impl fmt::Display for CacheError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Full { capacity } => write!(f, "the cache holds {capacity} entries already"),
            Self::Expired(age) => write!(f, "the entry expired {age:?} ago"),
            Self::Poisoned => f.write_str("a writer panicked"),
        }
    }
}

struct Entry<V> {
    value: V,
    inserted: Instant,
    last_used: u64,
}

pub trait Clock {
    type Instant: Copy;

    fn now(&self) -> Instant;

    fn elapsed(&self, since: Instant) -> Duration {
        self.now().duration_since(since)
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    type Instant = Instant;

    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// Evicts the entry that was used least recently.
pub struct LruCache<K, V, C = SystemClock> {
    entries: HashMap<K, Entry<V>>,
    capacity: usize,
    time_to_live: Option<Duration>,
    tick: u64,
    clock: C,
}

impl<K, V> LruCache<K, V>
where
    K: Eq + Hash + Clone,
{
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self::with_clock(capacity, SystemClock)
    }
}

impl<K, V, C> LruCache<K, V, C>
where
    K: Eq + Hash + Clone,
    C: Clock,
{
    #[must_use]
    pub fn with_clock(
        capacity: usize,
        clock: C, // injected in tests
    ) -> Self {
        Self {
            entries: HashMap::with_capacity(capacity),
            capacity: capacity.max(1),
            time_to_live: None,
            tick: 0,
            clock,
        }
    }

    pub fn time_to_live(mut self, limit: Duration) -> Self {
        self.time_to_live = Some(limit);
        self
    }

    pub fn get(&mut self, key: &K) -> Result<Option<&V>> {
        self.tick += 1;
        let tick = self.tick;
        let Some(entry) = self.entries.get_mut(key) else {
            return Ok(None);
        };
        let age = self.clock.elapsed(entry.inserted);
        if let Some(limit) = self.time_to_live.filter(|limit| age > *limit) {
            return Err(CacheError::Expired(age - limit));
        }
        entry.last_used = tick;
        Ok(Some(&entry.value))
    }

    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        fn oldest<K: Clone, V>(entries: &HashMap<K, Entry<V>>) -> Option<K> {
            entries.iter().min_by_key(|(_, e)| e.last_used).map(|(k, _)| k.clone())
        }

        self.tick += 1;
        if self.entries.len() >= self.capacity && !self.entries.contains_key(&key) {
            if let Some(victim) = oldest(&self.entries) {
                self.entries.remove(&victim);
            }
        }
        let entry = Entry { value, inserted: self.clock.now(), last_used: self.tick };
        self.entries.insert(key, entry).map(|old| old.value)
    }

    pub async fn insert_with<F, Fut>(&mut self, key: K, load: F) -> Result<&V>
    where
        F: FnOnce(&K) -> Fut,
        Fut: Future<Output = Result<V>>,
    {
        if !self.entries.contains_key(&key) {
            let value = load(&key).await?;
            self.insert(key.clone(), value);
        }
        self.get(&key)?.ok_or(CacheError::Poisoned)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[macro_export]
macro_rules! cache {
    ($($key:expr => $value:expr),* $(,)?) => {{
        let mut cache = $crate::LruCache::new($crate::DEFAULT_CAPACITY);
        $(cache.insert($key, $value);)*
        cache
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_the_least_recently_used() {
        let mut cache = LruCache::new(2);
        cache.insert("a", 1);
        cache.insert("b", 2);
        cache.get(&"a").unwrap();
        cache.insert("c", 3);
        assert_eq!(cache.get(&"b"), Ok(None));
        assert_eq!(cache.get(&"a"), Ok(Some(&1)));
    }

    #[test]
    fn expires() {
        let mut cache = LruCache::new(1).time_to_live(Duration::ZERO);
        cache.insert("a", 1);
        assert!(matches!(cache.get(&"a"), Err(CacheError::Expired(_))));
    }
}
