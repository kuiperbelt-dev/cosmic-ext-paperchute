//! The threads pages are worked on with: fewer than the machine has, and at a
//! lower priority, so the desktop stays responsive.

use std::sync::OnceLock;

use rayon::{ThreadPool, ThreadPoolBuilder};

/// Never more than this many, whatever the machine.
const MOST: usize = 8;

/// Half of `cores`, at least one and at most `MOST`.
pub fn share_of(cores: usize) -> usize {
    (cores / 2).clamp(1, MOST)
}

fn pool() -> Option<&'static ThreadPool> {
    static POOL: OnceLock<Option<ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        ThreadPoolBuilder::new()
            .num_threads(share_of(cores))
            .thread_name(|i| format!("pages-{i}"))
            .start_handler(|_| {
                // Each thread has its own priority on Linux.
                let _ = rustix::process::nice(5);
            })
            .build()
            .ok()
    })
    .as_ref()
}

/// A pool of one thread, for work that waits for everything else. It has the priority of
/// the thread that makes it.
pub fn alone() -> Option<ThreadPool> {
    ThreadPoolBuilder::new()
        .num_threads(1)
        .thread_name(|_| "one".into())
        .build()
        .ok()
}

/// Runs `work` on the limited threads. Work that is already on a rayon pool
/// stays there.
pub fn run<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    match pool() {
        Some(pool) if rayon::current_thread_index().is_none() => pool.install(work),
        _ => work(),
    }
}
