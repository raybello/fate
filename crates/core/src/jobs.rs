//! Background jobs: one [`JobPool`] API for native threads and browser
//! workers (FATE-18, `docs/architecture/threading.md`).
//!
//! - Natively the pool is rayon's global pool.
//! - In a threaded browser build (`+atomics`, through wasm-bindgen-rayon)
//!   it is the same rayon pool, running on web workers that share the wasm
//!   memory. JavaScript sizes it with `initThreadPool(n)`.
//! - In a single-threaded browser build (the stable default), jobs run
//!   inline on the calling thread, and the pool reports one thread.
//!
//! Jobs are for work outside the deterministic sim: terrain generation,
//! meshing, decoding. [`JobPool::map`] returns results in input order, so
//! callers that need a stable order get it for free.
//!
//! Browser frame work polls background jobs. Synchronous simulation jobs
//! use [`JobPool::for_sync`] to run inline on the web and keep tick order.

use std::sync::mpsc;

/// True when this build can run jobs on more than one thread: every native
/// target, and wasm32 built with `+atomics`.
pub const THREADED: bool = cfg!(any(not(target_arch = "wasm32"), target_feature = "atomics"));

/// The process-wide job pool. Cheap to copy; all handles share one pool.
#[derive(Copy, Clone, Debug, Default)]
pub struct JobPool {
    inline: bool,
}

/// A job started with [`JobPool::spawn`].
#[derive(Debug)]
pub struct JobHandle<T> {
    rx: mpsc::Receiver<T>,
    done: Option<T>,
}

impl<T> JobHandle<T> {
    /// The result, if the job has finished. Never blocks.
    pub fn try_take(&mut self) -> Option<T> {
        self.done.take().or_else(|| self.rx.try_recv().ok())
    }

    /// Waits for the job and returns its result.
    ///
    /// # Panics
    ///
    /// If the job panicked.
    pub fn join(mut self) -> T {
        match self.done.take() {
            Some(v) => v,
            None => self.rx.recv().expect("job panicked"),
        }
    }
}

impl JobPool {
    /// The global pool.
    pub fn global() -> Self {
        Self::default()
    }

    /// Runs jobs inline on the web so a synchronous sim tick never waits on
    /// the browser main thread. Native callers still use the global pool.
    pub fn for_sync() -> Self {
        Self {
            inline: cfg!(target_arch = "wasm32"),
        }
    }

    /// Threads that run jobs: rayon's thread count, or 1 in a single-threaded
    /// build. In the threaded browser build this creates rayon's global pool,
    /// so call it only after JavaScript has run `initThreadPool(n)`.
    pub fn threads(&self) -> usize {
        if THREADED && !self.inline {
            rayon::current_num_threads()
        } else {
            1
        }
    }

    /// Runs `job` on the pool and returns a handle to its result.
    pub fn spawn<T, F>(&self, job: F) -> JobHandle<T>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        if !THREADED || self.inline {
            // rayon's single-thread fallback may never run a spawned job, so
            // run it now.
            return JobHandle {
                rx: mpsc::channel().1,
                done: Some(job()),
            };
        }
        let (tx, rx) = mpsc::channel();
        rayon::spawn(move || {
            let _ = tx.send(job());
        });
        JobHandle { rx, done: None }
    }

    /// Applies `f` to every item on the pool and returns the results in input
    /// order.
    pub fn map<I, T, F>(&self, items: Vec<I>, f: F) -> Vec<T>
    where
        I: Send,
        T: Send,
        F: Fn(I) -> T + Send + Sync,
    {
        if !THREADED || self.inline {
            return items.into_iter().map(f).collect();
        }
        use rayon::prelude::*;
        items.into_par_iter().map(f).collect()
    }

    /// Runs `f(0..n)` and returns the results in index order: a scoped
    /// fork-join in which **the calling thread works too** (FATE-131,
    /// after micropool). `f` may borrow from the caller.
    ///
    /// - The caller and up to `threads() - 1` helpers take indices from one
    ///   shared counter, so the work balances itself and the caller is
    ///   never idle while there is work.
    /// - Natively the helpers run on a small pool of their own, kept for
    ///   this critical-path work, so they start at once even while the
    ///   main pool is busy with background jobs (meshing, colliders).
    ///   The threaded web build cannot start more threads, so there they
    ///   share the main pool.
    /// - A helper that starts after the counter ran out returns at once.
    /// - In a single-threaded build it is a plain loop.
    ///
    /// For work on the frame's critical path (the sim's far chunk loads),
    /// where waiting on the pool would cost a frame.
    pub fn scope_map<R, F>(&self, n: usize, f: F) -> Vec<R>
    where
        R: Send,
        F: Fn(usize) -> R + Sync,
    {
        if !THREADED || self.inline || n < 2 || self.threads() < 2 {
            return (0..n).map(f).collect();
        }
        use std::sync::Mutex;
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        let next = AtomicUsize::new(0);
        let slots: Vec<Mutex<Option<R>>> = (0..n).map(|_| Mutex::new(None)).collect();
        let drain = || {
            loop {
                let i = next.fetch_add(1, Relaxed);
                if i >= n {
                    return;
                }
                let r = f(i);
                *slots[i].lock().expect("slot") = Some(r);
            }
        };
        let helpers = (self.threads() - 1).min(n - 1);
        let drain = &drain;
        match critical_pool() {
            Some(pool) => pool.in_place_scope(|s| {
                for _ in 0..helpers {
                    s.spawn(move |_| drain());
                }
                drain();
            }),
            None => rayon::in_place_scope(|s| {
                for _ in 0..helpers {
                    s.spawn(move |_| drain());
                }
                drain();
            }),
        }
        slots
            .into_iter()
            .map(|m| m.into_inner().expect("slot").expect("every index ran"))
            .collect()
    }
}

/// The helpers' own pool for [`JobPool::scope_map`]: one thread fewer than
/// the main pool, natively; none on the web (its threads come only from
/// JavaScript).
fn critical_pool() -> Option<&'static rayon::ThreadPool> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
        POOL.get_or_init(|| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(rayon::current_num_threads().saturating_sub(1).max(1))
                .thread_name(|i| format!("fate-critical-{i}"))
                .build()
                .ok()
        })
        .as_ref()
    }
    #[cfg(target_arch = "wasm32")]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_and_join_return_the_result() {
        let pool = JobPool::global();
        let handles: Vec<_> = (0..8u64).map(|i| pool.spawn(move || i * i)).collect();
        let out: Vec<u64> = handles.into_iter().map(JobHandle::join).collect();
        assert_eq!(out, [0, 1, 4, 9, 16, 25, 36, 49]);
    }

    #[test]
    fn map_keeps_input_order() {
        let out = JobPool::global().map((0..1000).collect(), |i: u32| i * 2);
        assert!(out.iter().enumerate().all(|(i, v)| *v == 2 * i as u32));
    }

    #[test]
    fn scope_map_keeps_order_borrows_and_uses_the_caller() {
        let data: Vec<u64> = (0..500).collect();
        let main = std::thread::current().id();
        let on_main = std::sync::atomic::AtomicUsize::new(0);
        let out = JobPool::global().scope_map(data.len(), |i| {
            if std::thread::current().id() == main {
                on_main.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            // Some work, so the helpers get a share.
            (0..2000u64).fold(data[i], |a, k| a.wrapping_mul(31).wrapping_add(k)) ^ data[i]
        });
        let want: Vec<u64> = data
            .iter()
            .map(|&d| (0..2000u64).fold(d, |a, k| a.wrapping_mul(31).wrapping_add(k)) ^ d)
            .collect();
        assert_eq!(out, want);
        assert!(on_main.into_inner() > 0, "the caller worked");
    }

    #[test]
    fn scope_map_returns_while_the_pool_is_busy() {
        // Fill the pool with slow jobs: the caller does all the work itself
        // and does not wait for them.
        let pool = JobPool::global();
        let busy: Vec<_> = (0..pool.threads())
            .map(|_| pool.spawn(|| std::thread::sleep(std::time::Duration::from_millis(300))))
            .collect();
        let t = std::time::Instant::now();
        let out = pool.scope_map(64, |i| i * 2);
        assert_eq!(out, (0..64).map(|i| i * 2).collect::<Vec<_>>());
        assert!(
            t.elapsed() < std::time::Duration::from_millis(150),
            "{:?}",
            t.elapsed()
        );
        for b in busy {
            b.join();
        }
    }

    #[test]
    fn native_builds_are_threaded() {
        const { assert!(THREADED) };
        assert!(JobPool::global().threads() >= 1);
    }
}
