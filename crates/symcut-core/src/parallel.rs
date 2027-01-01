//! Spreads work over threads that each keep one parser.

use std::{
    num::NonZeroUsize,
    panic::resume_unwind,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, RecvError, SyncSender, TrySendError, sync_channel},
    },
    thread,
};

/// More threads than this mostly wait for the disk.
const MAX_THREADS: usize = 8;
/// Threads that open files at the same time, when opening is most of the work. On macOS they wait for
/// each other in the kernel: on an idle M4, eight took 70 ms to read 10,000 files and four 41 ms.
const MAX_READERS: usize = if cfg!(target_os = "macos") {
    4
} else {
    MAX_THREADS
};
/// Items that change threads in one go.
const CHUNK: usize = 16;
/// Chunks that may wait for a thread, which bounds the memory for items.
const WAITING_CHUNKS: usize = 64;

fn threads() -> usize {
    let available = thread::available_parallelism().map_or(4, NonZeroUsize::get);
    available.min(MAX_THREADS)
}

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
        many => threads().min(many),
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

/// What a first look at an item comes to.
pub(crate) enum Look<M, R> {
    /// There is nothing to say about it.
    Nothing,
    /// A result without more work.
    Done(R),
    /// Something to work on.
    More(M),
}

/// Takes a first look at every item and works on those that deserve it, while `items` are still
/// being found. The results are in the order of the items.
///
/// `items` runs on this thread. Few threads take the first look, which is for work that the system does
/// one at a time, and the others help with the rest. `state` is made once for each thread that needs it.
/// However many items there are, only a fixed number of them is held at any time.
pub(crate) fn pipeline<T: Send, M: Send, S, R: Send>(
    mut items: impl Iterator<Item = T>,
    look: impl Fn(T) -> Look<M, R> + Sync,
    state: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, M) -> R + Sync,
) -> Vec<R> {
    let readers = threads().min(MAX_READERS);
    let helpers = threads() - readers;
    let (send_chunk, chunks) = sync_channel::<(usize, Vec<T>)>(WAITING_CHUNKS);
    let (send_work, waiting) = sync_channel::<(usize, M)>(helpers);
    let (chunks, waiting) = (Mutex::new(chunks), Mutex::new(waiting));

    let read = |(first, chunk): (usize, Vec<T>), others: &SyncSender<_>, own: &mut Worker<S, R>| {
        for (at, item) in (first..).zip(chunk) {
            match look(item) {
                Look::Nothing => {}
                Look::Done(result) => own.done.push((at, result)),
                Look::More(more) => match others.try_send((at, more)) {
                    Ok(()) => {}
                    // All helpers have enough to do.
                    Err(TrySendError::Full(more) | TrySendError::Disconnected(more)) => {
                        own.work(more, &state, &work);
                    }
                },
            }
        }
    };
    let help = |own: &mut Worker<S, R>| {
        while let Ok(more) = receive(&waiting) {
            own.work(more, &state, &work);
        }
    };
    let mut results = thread::scope(|scope| {
        let reader = || {
            let send_work = send_work.clone();
            let (read, chunks) = (&read, &chunks);
            move || {
                let mut own = Worker::default();
                while let Ok(chunk) = receive(chunks) {
                    read(chunk, &send_work, &mut own);
                }
                own.done
            }
        };
        let helper = || {
            let mut own = Worker::default();
            help(&mut own);
            own.done
        };
        // This thread does a part of everything, so a system that refuses more threads is only slower.
        let mut others = Vec::new();
        for _ in 1..readers {
            others.extend(thread::Builder::new().spawn_scoped(scope, reader()).ok());
        }
        for _ in 0..helpers {
            others.extend(thread::Builder::new().spawn_scoped(scope, helper).ok());
        }
        let mut own = Worker::default();
        for first in (0..).step_by(CHUNK) {
            let chunk: Vec<T> = items.by_ref().take(CHUNK).collect();
            if chunk.is_empty() {
                break;
            }
            match send_chunk.try_send((first, chunk)) {
                Ok(()) => {}
                Err(TrySendError::Full(chunk) | TrySendError::Disconnected(chunk)) => {
                    read(chunk, &send_work, &mut own);
                }
            }
        }
        drop(send_chunk);
        while let Ok(chunk) = receive(&chunks) {
            read(chunk, &send_work, &mut own);
        }
        // The helpers stop when the last reader has dropped its end.
        drop(send_work);
        help(&mut own);
        let mut results = own.done;
        for other in others {
            results.extend(other.join().unwrap_or_else(|panic| resume_unwind(panic)));
        }
        results
    });
    results.sort_unstable_by_key(|(at, _)| *at);
    results.into_iter().map(|(_, result)| result).collect()
}

/// What one thread of a [`pipeline`] has.
struct Worker<S, R> {
    state: Option<S>,
    done: Vec<(usize, R)>,
}

impl<S, R> Default for Worker<S, R> {
    fn default() -> Self {
        Self {
            state: None,
            done: Vec::new(),
        }
    }
}

impl<S, R> Worker<S, R> {
    fn work<M>(
        &mut self,
        (at, more): (usize, M),
        state: impl Fn() -> S,
        work: impl Fn(&mut S, M) -> R,
    ) {
        let result = work(self.state.get_or_insert_with(state), more);
        self.done.push((at, result));
    }
}

/// Waits for the next message. Fails when all senders are gone and everything was received.
fn receive<T>(from: &Mutex<Receiver<T>>) -> Result<T, RecvError> {
    from.lock().unwrap_or_else(PoisonError::into_inner).recv()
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
    #[test]
    fn a_pipeline_keeps_the_order_and_makes_state_only_for_work() {
        for count in [0, 1, 15, 16, 17, 5_000] {
            let made = AtomicUsize::new(0);
            let look = |n: usize| match n % 3 {
                0 => Look::Nothing,
                1 => Look::Done(n),
                _ => Look::More(n),
            };
            let state = || made.fetch_add(1, Ordering::Relaxed);
            let found = pipeline(0..count, look, state, |_, n| n);
            let expected: Vec<usize> = (0..count).filter(|n| n % 3 != 0).collect();
            assert_eq!(found, expected, "{count}");
            assert!(made.into_inner() <= MAX_THREADS);
        }
        let state = || panic!("no state is needed for a look");
        let found = pipeline(0..99, Look::<(), _>::Done, state, |(), ()| 0);
        assert_eq!(found.len(), 99);
    }

    #[test]
    fn a_pipeline_holds_few_items_at_a_time() {
        let (made, seen) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let items = (0..50_000).inspect(|_| {
            let waiting = made.fetch_add(1, Ordering::Relaxed) - seen.load(Ordering::Relaxed);
            assert!(waiting <= (WAITING_CHUNKS + MAX_THREADS + 2) * CHUNK);
        });
        let look = |_| {
            seen.fetch_add(1, Ordering::Relaxed);
            Look::<(), ()>::Nothing
        };
        assert_eq!(pipeline(items, look, || (), |(), ()| ()), []);
    }
}
