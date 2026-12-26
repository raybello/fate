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
//! A browser's main thread may not block, so [`JobHandle::join`] and
//! [`JobPool::map`] must only be called on the main thread in the
//! single-threaded build. The threaded build runs them from a worker.

use std::sync::mpsc;

/// True when this build can run jobs on more than one thread: every native
/// target, and wasm32 built with `+atomics`.
pub const THREADED: bool = cfg!(any(not(target_arch = "wasm32"), target_feature = "atomics"));

/// The process-wide job pool. Cheap to copy; all handles share one pool.
#[derive(Copy, Clone, Debug, Default)]
pub struct JobPool;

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
        JobPool
    }

    /// Threads that run jobs: rayon's thread count, or 1 in a single-threaded
    /// build. In the threaded browser build this creates rayon's global pool,
    /// so call it only after JavaScript has run `initThreadPool(n)`.
    pub fn threads(&self) -> usize {
        if THREADED {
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
        if !THREADED {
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
        if !THREADED {
            return items.into_iter().map(f).collect();
        }
        use rayon::prelude::*;
        items.into_par_iter().map(f).collect()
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
    fn native_builds_are_threaded() {
        const { assert!(THREADED) };
        assert!(JobPool::global().threads() >= 1);
    }
}
