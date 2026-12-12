//! Background work: a tiny pool of worker threads for the jobs that must
//! not stall the window (scanning ten thousand notes, measuring rows,
//! writing the backup). No Windows types, so the queue is tested
//! directly; it lives in `sys` because threads are the system's.
//!
//! A job hands its answer back on its own channel, which the app polls
//! once a frame with `try_recv` — nothing here ever calls into the app.
//! Dropping the pool waits for queued jobs to finish, so drop it where
//! waiting is acceptable (shutdown), not in a frame.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

type Job = Box<dyn FnOnce() + Send + 'static>;

/// A fixed set of workers sharing one queue.
pub struct Pool {
    queue: Option<Sender<Job>>,
    workers: Vec<JoinHandle<()>>,
}

impl Pool {
    /// A pool of `threads` workers. Zero means one per core, at most
    /// eight — Folio's background jobs are I/O, not a render farm.
    pub fn new(threads: usize) -> Pool {
        let threads = if threads == 0 {
            std::thread::available_parallelism().map_or(2, |cores| cores.get().min(8))
        } else {
            threads.min(64)
        };
        let (sender, receiver) = channel::<Job>();
        let receiver = Arc::new(Mutex::new(receiver));
        let mut workers = Vec::with_capacity(threads);
        for index in 0..threads {
            let receiver = Arc::clone(&receiver);
            let worker = std::thread::Builder::new()
                .name(format!("folio-pool-{index}"))
                .spawn(move || {
                    loop {
                        let job = {
                            let guard = receiver.lock().unwrap_or_else(|taken| taken.into_inner());
                            guard.recv()
                        };
                        match job {
                            Ok(job) => {
                                // A panicking job must not take a worker with
                                // it; its answer channel simply closes, which
                                // is how the app learns the job died.
                                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                            }
                            Err(_) => return,
                        }
                    }
                });
            match worker {
                Ok(worker) => workers.push(worker),
                // A thread that cannot start is not fatal while at least
                // one worker lives; with none, jobs queue and their
                // channels close when the pool drops.
                Err(_) if !workers.is_empty() => break,
                Err(_) => break,
            }
        }
        Pool {
            queue: Some(sender),
            workers,
        }
    }

    /// Queue `job`; its return value arrives on the channel handed back.
    /// If the job panics, or the pool is gone, the channel closes
    /// without a value.
    pub fn run<T, F>(&self, job: F) -> Receiver<T>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        let (sender, receiver) = channel();
        self.run_detached(move || {
            let _ = sender.send(job());
        });
        receiver
    }

    /// Queue `job` for its side effects; nobody waits for an answer.
    pub fn run_detached<F>(&self, job: F)
    where
        F: FnOnce() + Send + 'static,
    {
        if let Some(queue) = &self.queue {
            // A send error means every worker died; the job is dropped
            // and its answer channel closes. Nothing better exists here.
            let _ = queue.send(Box::new(job));
        }
    }

    /// How many workers actually started.
    pub fn workers(&self) -> usize {
        self.workers.len()
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // Closing the queue lets workers drain what is left, then leave.
        self.queue = None;
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

/// One named thread for a job with its own lifetime (the backup writer,
/// the watcher). The name shows in debuggers and crash dumps.
pub fn spawn_named<F>(name: &str, job: F) -> std::io::Result<JoinHandle<()>>
where
    F: FnOnce() + Send + 'static,
{
    std::thread::Builder::new()
        .name(name.to_string())
        .spawn(job)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    #[test]
    fn jobs_run_and_answer_on_their_channels() {
        let pool = Pool::new(2);
        let answers: Vec<Receiver<usize>> = (0..20).map(|n| pool.run(move || n * n)).collect();
        for (n, answer) in answers.into_iter().enumerate() {
            assert_eq!(answer.recv_timeout(Duration::from_secs(5)).unwrap(), n * n);
        }
    }

    #[test]
    fn a_panicking_job_closes_its_channel_and_the_pool_lives_on() {
        let pool = Pool::new(1);
        let dead: Receiver<()> = pool.run(|| panic!("job died"));
        assert!(dead.recv_timeout(Duration::from_secs(5)).is_err());
        let alive = pool.run(|| 42);
        assert_eq!(alive.recv_timeout(Duration::from_secs(5)).unwrap(), 42);
    }

    #[test]
    fn dropping_the_pool_finishes_queued_work() {
        let done = Arc::new(AtomicUsize::new(0));
        {
            let pool = Pool::new(2);
            for _ in 0..10 {
                let done = Arc::clone(&done);
                pool.run_detached(move || {
                    done.fetch_add(1, Ordering::SeqCst);
                });
            }
        }
        assert_eq!(done.load(Ordering::SeqCst), 10);
    }

    #[test]
    fn zero_threads_means_a_sane_number_of_workers() {
        let pool = Pool::new(0);
        assert!((1..=8).contains(&pool.workers()));
    }
}
