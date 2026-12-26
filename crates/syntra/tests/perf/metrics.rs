use syntra_lab::procstat;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::{Duration, Instant},
};

struct Heap;

#[global_allocator]
static HEAP: Heap = Heap;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static ALLOCS: AtomicUsize = AtomicUsize::new(0);

// SAFETY: All allocation operations forward the original pointer and layout to System.
unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: The caller supplies a valid nonempty layout.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            LIVE.fetch_add(layout.size(), Relaxed);
            ALLOCS.fetch_add(1, Relaxed);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        // SAFETY: Every pointer returned by this allocator belongs to System.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: The caller supplies the original layout and a valid new size.
        let new = unsafe { System.realloc(ptr, layout, size) };
        if !new.is_null() {
            LIVE.fetch_add(size.wrapping_sub(layout.size()), Relaxed);
            ALLOCS.fetch_add(1, Relaxed);
        }
        new
    }
}

#[derive(Clone, Copy, Default, serde::Serialize)]
pub struct Memory {
    heap_bytes: usize,
    working_set_bytes: u64,
    private_bytes: u64,
}

impl Memory {
    pub fn peak(&mut self) {
        let now = Self::sample();
        self.working_set_bytes = self.working_set_bytes.max(now.working_set_bytes);
        self.private_bytes = self.private_bytes.max(now.private_bytes);
        self.heap_bytes = self.heap_bytes.max(now.heap_bytes);
    }

    pub fn sample() -> Self {
        let p = procstat::memory(std::process::id());
        Self { heap_bytes: LIVE.load(Relaxed), working_set_bytes: p.working_set_bytes.unwrap(), private_bytes: p.private_bytes.unwrap() }
    }
}

pub struct Start {
    at: Instant,
    allocations: usize,
}

impl Start {
    pub fn now() -> Self {
        Self { allocations: ALLOCS.load(Relaxed), at: Instant::now() }
    }
    pub fn elapsed(&self) -> Duration {
        self.at.elapsed()
    }
}

#[derive(Default)]
pub struct Samples {
    times: Vec<Duration>,
    allocations: usize,
    memory: Memory,
}

impl Samples {
    pub fn add(&mut self, start: &Start) {
        self.record(start, start.elapsed());
    }
    pub fn record(&mut self, start: &Start, time: Duration) {
        self.allocations += ALLOCS.load(Relaxed) - start.allocations;
        self.times.push(time);
    }
    pub fn snapshot(&mut self) {
        self.memory = Memory::sample();
    }
}

#[derive(serde::Serialize)]
struct Row {
    stage: &'static str,
    n: usize,
    p50_ms: f64,
    p95_ms: f64,
    p99_ms: f64,
    max_ms: f64,
    allocations_per_sample: usize,
    #[serde(flatten)]
    memory: Memory,
}

#[derive(Default)]
pub struct Report(Vec<Row>);
impl Report {
    pub fn push(&mut self, stage: &'static str, mut samples: Samples) {
        let n = samples.times.len();
        assert!(n > 0);
        samples.times.sort_unstable();
        if samples.memory.working_set_bytes == 0 {
            samples.snapshot();
        }
        let ms = |p: usize| samples.times[(n * p).div_ceil(100) - 1].as_secs_f64() * 1000.;
        self.0.push(Row { stage, n, p50_ms: ms(50usize), p95_ms: ms(95), p99_ms: ms(99), max_ms: ms(100), allocations_per_sample: samples.allocations / n, memory: samples.memory });
    }

    pub fn print(&self) {
        println!("\n{:<19} {:>4} {:>9} {:>9} {:>9} {:>9} {:>8} {:>8} {:>8} {:>8}", "stage", "n", "p50 ms", "p95 ms", "p99 ms", "max ms", "allocs", "heap MiB", "WS MiB", "priv MiB");
        for row in &self.0 {
            let m = row.memory;
            let mib = |b: u64| b as f64 / 1048576.;
            println!("{:<19} {:4} {:9.3} {:9.3} {:9.3} {:9.3} {:8} {:8.2} {:8.2} {:8.2}", row.stage, row.n, row.p50_ms, row.p95_ms, row.p99_ms, row.max_ms, row.allocations_per_sample, mib(m.heap_bytes as u64), mib(m.working_set_bytes), mib(m.private_bytes));
        }
        for row in &self.0 {
            println!("{}", serde_json::to_string(row).unwrap());
        }
    }
}
