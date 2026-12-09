// Stress-test core: allocation, pattern write/verify loop, worker threads.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, Receiver, channel};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pattern {
    Incrementing,
    Constant,
    Alternating,
    WalkingOne,
}

impl Pattern {
    fn value(&self, i: usize) -> u64 {
        match self {
            Pattern::Incrementing => i as u64,
            Pattern::Constant => 0xDEAD_BEEF_DEAD_BEEF,
            Pattern::Alternating => {
                if i % 2 == 0 { u64::MAX } else { 0 }
            }
            Pattern::WalkingOne => 1u64 << (i % 64),
        }
    }
}

impl std::fmt::Display for Pattern {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            Pattern::Incrementing => "Incrementing",
            Pattern::Constant => "0xDEADBEEF constant",
            Pattern::Alternating => "Alternating all-1s / 0s",
            Pattern::WalkingOne => "Walking one-bit",
        };
        write!(f, "{s}")
    }
}

#[derive(Clone)]
pub struct WorkerReport {
    pub id: usize,
    pub allocated_mb: usize,
    pub bytes_touched: u64,
    pub iterations: u64,
    pub errors: u64,
    pub oom: bool,
    pub elapsed: Duration,
}

pub enum Event {
    Allocated { id: usize, mb: usize },
    Iteration { id: usize, iter: u64 },
    Done(WorkerReport),
}

pub struct TestHandle {
    pub rx: Receiver<Event>,
    pub stop: Arc<AtomicBool>,
}

/// Spawn `threads` workers, each grabbing `mb_per_thread` MiB (split evenly
/// from a total pool) and stress-testing until `duration` elapses or stop.
pub fn start_test(
    threads: usize,
    total_mb: usize,
    duration: Duration,
    pattern: Pattern,
) -> TestHandle {
    let (tx, rx) = channel::<Event>();
    let stop = Arc::new(AtomicBool::new(false));

    let per = total_mb / threads.max(1);

    for id in 0..threads {
        let stop = Arc::clone(&stop);
        let tx = tx.clone();
        thread::spawn(move || run_worker(id, per, duration, pattern, stop, tx));
    }
    drop(tx); // rx closes only when all workers are done

    TestHandle { rx, stop }
}

fn run_worker(
    id: usize,
    mb: usize,
    duration: Duration,
    pattern: Pattern,
    stop: Arc<AtomicBool>,
    tx: Sender<Event>,
) {
    let target_bytes = mb.saturating_mul(1024 * 1024);
    const CHUNK_WORDS: usize = (64 * 1024 * 1024) / 8; // 64 MiB

    // Allocate in 64 MiB chunks with try_reserve so OOM is graceful,
    // never a hard process abort.
    let mut buf: Vec<u64> = Vec::new();
    let mut oom = false;
    while buf.len() * 8 < target_bytes {
        match buf.try_reserve_exact(CHUNK_WORDS) {
            Ok(()) => {
                buf.resize(buf.len() + CHUNK_WORDS, 0);
            }
            Err(_) => {
                oom = true;
                break;
            }
        }
        let _ = tx.send(Event::Allocated { id, mb: buf.len() * 8 / (1024 * 1024) });
    }

    let allocated_mb = buf.len() * 8 / (1024 * 1024);
    let n = buf.len();

    if n == 0 {
        let _ = tx.send(Event::Done(WorkerReport {
            id, allocated_mb: 0, bytes_touched: 0,
            iterations: 0, errors: 0, oom: true, elapsed: Duration::ZERO,
        }));
        return;
    }

    let start = Instant::now();
    let mut iter = 0u64;
    let mut errors = 0u64;
    let mut bytes_touched = 0u64;

    while !stop.load(Ordering::Relaxed) && start.elapsed() < duration {
        // Pass 1: write the pattern.
        for i in 0..n {
            buf[i] = pattern.value(i);
        }
        // Pass 2: read back and verify.
        for i in 0..n {
            if buf[i] != pattern.value(i) {
                errors += 1;
            }
        }
        bytes_touched += (n * 16) as u64; // write + read
        iter += 1;
        let _ = tx.send(Event::Iteration { id, iter });
    }

    let _ = tx.send(Event::Done(WorkerReport {
        id,
        allocated_mb,
        bytes_touched,
        iterations: iter,
        errors,
        oom,
        elapsed: start.elapsed(),
    }));
    // buf drops here -> memory returned to the OS
}

pub fn format_bytes(b: u64) -> String {
    const GB: f64 = 1_073_741_824.0; // 1024^3
    const MB: f64 = 1_048_576.0;     // 1024^2
    if b as f64 >= GB {
        format!("{:.2} GiB", b as f64 / GB)
    } else {
        format!("{:.1} MiB", b as f64 / MB)
    }
}