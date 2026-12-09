//! `STEINS_MEMORY_REPORT=1` (issue #1206, part of #890): the opt-in memory
//! report, so a run's footprint can be read per phase rather than inferred from
//! one peak figure.
//!
//! Two numbers say different things. The **footprint** is what the operating
//! system charges the process (macOS `ri_phys_footprint`, Linux `VmRSS`), and
//! its lifetime maximum is the figure a memory ceiling is judged on. The
//! **live heap** is what the process has asked the allocator for and not yet
//! given back, counted by a wrapper over the system allocator; the gap between
//! the two is allocator retention and fragmentation. Both are printed after
//! each phase line of the progress channel (see `progress.rs`), which the
//! variable also turns on.
//!
//! Off, the counting allocator costs one relaxed load per allocation call and
//! the report prints nothing, so a run is byte-identical to one without it.
//!
//! Allocations made before [`init`] are not counted, so freeing one can lower
//! `live` and `blocks` by a few KB (hence the clamp at zero on a read).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};

/// Setting this to `1` turns the report on, as `STEINS_PROGRESS` does for
/// progress. Only `1` does.
pub(crate) const MEMORY_REPORT_ENV: &str = "STEINS_MEMORY_REPORT";

/// A `System` allocator that counts live bytes and blocks while enabled.
///
/// The counters are signed: a block allocated before counting began and freed
/// after it takes the count below zero, which a read clamps to zero.
struct Counting {
    enabled: AtomicBool,
    live: AtomicIsize,
    /// The highest `live` seen since the last [`Counting::lap`].
    high: AtomicIsize,
    blocks: AtomicIsize,
}

impl Counting {
    const fn new() -> Self {
        Self {
            enabled: AtomicBool::new(false),
            live: AtomicIsize::new(0),
            high: AtomicIsize::new(0),
            blocks: AtomicIsize::new(0),
        }
    }

    fn on(&self) -> bool {
        self.enabled.load(Relaxed)
    }

    fn grew(&self, bytes: usize) {
        let now = self.live.fetch_add(bytes as isize, Relaxed) + bytes as isize;
        self.high.fetch_max(now, Relaxed);
    }

    fn shrank(&self, bytes: usize) {
        self.live.fetch_sub(bytes as isize, Relaxed);
    }

    /// Live bytes, the high-water mark since the previous lap (starting the
    /// next one at the current level), and live blocks.
    ///
    /// It reads `live` and then swaps `high` in two steps, so a peak can be
    /// split across a phase boundary; boundaries are quiet in practice.
    fn lap(&self) -> Heap {
        let live = self.live.load(Relaxed).max(0);
        let high = self.high.swap(live, Relaxed).max(live);
        Heap { live, high, blocks: self.blocks.load(Relaxed).max(0) }
    }
}

// SAFETY: every method forwards to `System` with the caller's arguments and
// returns its result unchanged; the counters are only bookkeeping.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() && self.on() {
            self.grew(layout.size());
            self.blocks.fetch_add(1, Relaxed);
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() && self.on() {
            self.grew(layout.size());
            self.blocks.fetch_add(1, Relaxed);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        if self.on() {
            self.shrank(layout.size());
            self.blocks.fetch_sub(1, Relaxed);
        }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let moved = unsafe { System.realloc(ptr, layout, new_size) };
        if !moved.is_null() && self.on() {
            if new_size >= layout.size() {
                self.grew(new_size - layout.size());
            } else {
                self.shrank(layout.size() - new_size);
            }
        }
        moved
    }
}

#[global_allocator]
static ALLOC: Counting = Counting::new();

/// One reading of the counted heap, in bytes and blocks.
struct Heap {
    live: isize,
    high: isize,
    blocks: isize,
}

/// Read [`MEMORY_REPORT_ENV`] and start counting if it asks. First thing in
/// `main`, so nearly every allocation of the run is seen.
pub(crate) fn init() {
    if std::env::var_os(MEMORY_REPORT_ENV).is_some_and(|v| v == "1") {
        ALLOC.enabled.store(true, Relaxed);
    }
}

/// Whether the report is on.
pub(crate) fn enabled() -> bool {
    ALLOC.on()
}

/// Print the memory line for `phase`, which has just finished. Nothing when
/// the report is off.
pub(crate) fn report(phase: &str) {
    if !enabled() {
        return;
    }
    let heap = ALLOC.lap();
    let footprint = match footprint() {
        Some((now, peak)) => format!(" footprint={} footprint_peak={}", mb(now), mb(peak)),
        None => String::new(),
    };
    errln!(
        "steins: memory: {phase}:{footprint} live={} live_high_in_phase={} blocks={}",
        mb(heap.live as u64),
        mb(heap.high as u64),
        heap.blocks
    );
}

/// Bytes as megabytes (10^6 bytes) to one decimal.
fn mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1e6)
}

/// The process's footprint and its lifetime maximum, in bytes, from
/// `proc_pid_rusage` (`ri_phys_footprint`, which counts compressed and swapped
/// pages that the resident set leaves out).
#[cfg(target_os = "macos")]
fn footprint() -> Option<(u64, u64)> {
    // SAFETY: `proc_pid_rusage` fills a `rusage_info_v4` for flavor 4; a zeroed
    // one is a valid value for it, and the call is for our own pid.
    unsafe {
        let mut info: libc::rusage_info_v4 = std::mem::zeroed();
        let buffer = std::ptr::addr_of_mut!(info).cast::<libc::rusage_info_t>();
        let pid = libc::getpid();
        if libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, buffer) != 0 {
            return None;
        }
        Some((info.ri_phys_footprint, info.ri_lifetime_max_phys_footprint))
    }
}

/// The resident set and its high-water mark (`VmRSS`, `VmHWM`).
#[cfg(target_os = "linux")]
fn footprint() -> Option<(u64, u64)> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let kib = |key: &str| -> Option<u64> {
        let rest = status.lines().find_map(|l| l.strip_prefix(key))?;
        Some(rest.trim().strip_suffix("kB")?.trim().parse::<u64>().ok()? * 1024)
    };
    Some((kib("VmRSS:")?, kib("VmHWM:")?))
}

/// No footprint source here: the line omits both fields.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn footprint() -> Option<(u64, u64)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A private counter, so other threads' allocations cannot move it.
    fn counted() -> Counting {
        let c = Counting::new();
        c.enabled.store(true, Relaxed);
        c
    }

    #[test]
    fn live_returns_to_its_start_after_alloc_realloc_and_free() {
        let c = counted();
        let start = c.lap();
        let small = Layout::from_size_align(100, 8).unwrap();
        let zeroed = Layout::from_size_align(64, 8).unwrap();
        unsafe {
            let a = c.alloc(small);
            let z = c.alloc_zeroed(zeroed);
            assert_eq!(c.lap().live - start.live, 164);
            assert_eq!(c.lap().blocks - start.blocks, 2);
            let a = c.realloc(a, small, 1000);
            assert_eq!(c.lap().live - start.live, 1064);
            let a = c.realloc(a, Layout::from_size_align(1000, 8).unwrap(), 10);
            assert_eq!(c.lap().live - start.live, 74);
            c.dealloc(a, Layout::from_size_align(10, 8).unwrap());
            c.dealloc(z, zeroed);
        }
        let end = c.lap();
        assert_eq!((end.live, end.blocks), (start.live, start.blocks));
    }

    #[test]
    fn the_high_water_mark_restarts_at_each_lap() {
        let c = counted();
        let layout = Layout::from_size_align(4096, 8).unwrap();
        let block = unsafe { c.alloc(layout) };
        unsafe { c.dealloc(block, layout) };
        assert_eq!(c.lap().high, 4096, "the peak inside the lap survives the free");
        assert_eq!(c.lap().high, 0, "the next lap starts at the current level");
    }

    #[test]
    fn a_disabled_counter_counts_nothing() {
        let c = Counting::new();
        let layout = Layout::from_size_align(256, 8).unwrap();
        let block = unsafe { c.alloc(layout) };
        unsafe { c.dealloc(block, layout) };
        let heap = c.lap();
        assert_eq!((heap.live, heap.high, heap.blocks), (0, 0, 0));
    }
}
