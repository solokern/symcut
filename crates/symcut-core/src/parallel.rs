//! Spreads work over threads that each keep one parser.

use std::{
    num::NonZeroUsize,
    panic::resume_unwind,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

/// More threads than this mostly wait for the disk.
const MAX_THREADS: usize = 8;

/// Maps in parallel and keeps the order. Each thread makes one `state` and reuses it.
pub(crate) fn map<T: Sync, S, R: Send>(
    items: &[T],
    state: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, &T) -> R + Sync,
) -> Vec<R> {
    if items.is_empty() {
        return Vec::new();
    }
    let next = AtomicUsize::new(0);
    let run = || {
        let mut state = state();
        let mut done = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(at) else {
                return done;
            };
            done.push((at, work(&mut state, item)));
        }
    };
    let threads = match items.len() {
        1 => 1,
        many => thread::available_parallelism()
            .map_or(4, NonZeroUsize::get)
            .min(MAX_THREADS)
            .min(many),
    };
    let mut results = thread::scope(|scope| {
        // This thread works as well, so a system that refuses more threads is only slower.
        let helpers: Vec<_> = (1..threads)
            .filter_map(|_| thread::Builder::new().spawn_scoped(scope, run).ok())
            .collect();
        let mut results = run();
        for helper in helpers {
            results.extend(helper.join().unwrap_or_else(|panic| resume_unwind(panic)));
        }
        results
    });
    results.sort_unstable_by_key(|(at, _)| *at);
    results.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_order_and_one_state_per_thread() {
        let made = AtomicUsize::new(0);
        let items: Vec<usize> = (0..500).collect();
        let state = || made.fetch_add(1, Ordering::Relaxed);
        let doubled = map(&items, state, |_, n| n * 2);
        assert_eq!(doubled, items.iter().map(|n| n * 2).collect::<Vec<_>>());
        assert!((1..=MAX_THREADS).contains(&made.into_inner()));
    }

    #[test]
    fn nothing_in_nothing_out() {
        let state = || panic!("no state is needed for nothing");
        assert_eq!(map(&[] as &[u8], state, |(), n| *n), [0u8; 0]);
    }
}
