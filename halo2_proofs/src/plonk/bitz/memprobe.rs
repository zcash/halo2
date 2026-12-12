//! EXPERIMENT (prover memory): a probe for the heap memory of the prover.
//!
//! The cargo feature `unstable-bitz-memprobe` turns the probe on. Without
//! the feature, each function in this file is empty, so the calls cost
//! nothing.
//!
//! A binary installs the allocator:
//!
//! ```ignore
//! #[global_allocator]
//! static PROBE: halo2_proofs::plonk::bitz::memprobe::Probe =
//!     halo2_proofs::plonk::bitz::memprobe::Probe;
//! ```
//!
//! The allocator counts the live bytes and the peak of the live bytes. The
//! counts are requested bytes. They do not hold the loss of the system
//! allocator, the stacks or the code.
//!
//! [`mark`] ends a stage. When the environment variable `HALO2_BITZ_MEM` is
//! set, it prints one line: the live bytes at the entry of the stage, the
//! peak inside the stage and the live bytes at its end, and the physical
//! footprint of the process at the mark (macOS). Then the next stage starts.
//!
//! When `HALO2_BITZ_MEM_SITES` is set, the probe also keeps a table of the
//! large live buffers (4 MiB or more; `HALO2_BITZ_MEM_LARGE` gives another
//! limit in bytes). A mark then prints the buffers that were live at the
//! peak of its stage: bytes, alignment and the functions that made the
//! allocation. The alignment tells the element type apart: 16 for a
//! GF(2^128) element, 8 for a `u64` or a Pallas element, 1 for bytes.
//! This mode takes a backtrace for each large buffer. Do not read times
//! from such a run.

#[cfg(feature = "unstable-bitz-memprobe")]
pub use enabled::*;

#[cfg(not(feature = "unstable-bitz-memprobe"))]
pub use disabled::*;

#[cfg(not(feature = "unstable-bitz-memprobe"))]
mod disabled {
    /// End a stage. Without the feature this does nothing.
    #[inline(always)]
    pub fn mark(_name: &str) {}

    /// The live heap bytes. Without the feature this is zero.
    #[inline(always)]
    pub fn live() -> usize {
        0
    }
}

#[cfg(feature = "unstable-bitz-memprobe")]
#[allow(unsafe_code)]
mod enabled {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::{Cell, UnsafeCell};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

    /// The allocator that counts. It passes each request to the system
    /// allocator.
    #[derive(Debug)]
    pub struct Probe;

    static LIVE: AtomicUsize = AtomicUsize::new(0);
    /// The peak of the live bytes since the last mark.
    static PEAK: AtomicUsize = AtomicUsize::new(0);
    /// The peak of the live bytes since the start of the process.
    static TOP: AtomicUsize = AtomicUsize::new(0);
    /// The live bytes at the last mark.
    static ENTRY: AtomicUsize = AtomicUsize::new(0);
    /// The peak went up after the last copy of the table.
    static PEAK_MOVED: AtomicBool = AtomicBool::new(false);
    /// 0: not read. 1: off. 2: on.
    static SITES: AtomicUsize = AtomicUsize::new(0);
    static LARGE: AtomicUsize = AtomicUsize::new(1 << 20);
    static LOCK: AtomicBool = AtomicBool::new(false);

    const SLOTS: usize = 8192;

    #[derive(Clone, Copy)]
    struct Slot {
        address: usize,
        bytes: usize,
        align: usize,
        site: usize,
    }

    const EMPTY: Slot = Slot {
        address: 0,
        bytes: 0,
        align: 0,
        site: 0,
    };

    struct Table {
        live: [Slot; SLOTS],
        /// The copy of `live` at the peak of the stage.
        peak: [Slot; SLOTS],
        /// The text of each site. A slot holds an index.
        sites: Vec<String>,
    }

    struct Shared(UnsafeCell<Table>);

    // SAFETY: each access holds `LOCK`.
    unsafe impl Sync for Shared {}

    static TABLE: Shared = Shared(UnsafeCell::new(Table {
        live: [EMPTY; SLOTS],
        peak: [EMPTY; SLOTS],
        sites: Vec::new(),
    }));

    thread_local! {
        /// The thread is inside the probe. Its requests are not tracked.
        static INSIDE: Cell<bool> = const { Cell::new(false) };
    }

    fn locked<R>(f: impl FnOnce(&mut Table) -> R) -> R {
        while LOCK
            .compare_exchange_weak(false, true, std::sync::atomic::Ordering::Acquire, Relaxed)
            .is_err()
        {
            std::hint::spin_loop();
        }
        // SAFETY: the lock gives the only reference to the table.
        let result = f(unsafe { &mut *TABLE.0.get() });
        LOCK.store(false, std::sync::atomic::Ordering::Release);
        result
    }

    /// Keep the table of the peak when the peak moved.
    fn keep_peak(table: &mut Table) {
        if PEAK_MOVED.swap(false, Relaxed) {
            table.peak = table.live;
        }
    }

    /// The functions of this workspace in the backtrace, nearest first.
    fn site() -> String {
        let trace = std::backtrace::Backtrace::force_capture().to_string();
        let mut names: Vec<&str> = Vec::new();
        for line in trace.lines() {
            let line = line.trim();
            let Some((_, name)) = line.split_once(": ") else {
                continue;
            };
            let ours = [
                "halo2_proofs::plonk::bitz",
                "halo2_proofs::plonk",
                "verifier::",
                "recursion::",
                "selfline::",
                "level2::",
                "step::",
                "hashonly::",
            ];
            if !ours.iter().any(|prefix| name.contains(prefix)) || name.contains("memprobe") {
                continue;
            }
            let name = name
                .trim_start_matches('<')
                .trim_start_matches("halo2_proofs::plonk::bitz::")
                .trim_start_matches("halo2_proofs::plonk::");
            if names.last() != Some(&name) {
                names.push(name);
            }
            if names.len() == 5 {
                break;
            }
        }
        names.join(" < ")
    }

    /// The thread enters the probe. `false`: it was inside already.
    fn enter() -> bool {
        INSIDE
            .try_with(|inside| !inside.replace(true))
            .unwrap_or(false)
    }

    fn leave() {
        let _ = INSIDE.try_with(|inside| inside.set(false));
    }

    /// Put a large buffer in the table. `raised`: its bytes set the peak.
    fn track(address: *mut u8, layout: Layout, raised: bool) {
        if SITES.load(Relaxed) != 2 || layout.size() < LARGE.load(Relaxed) || address.is_null() {
            return;
        }
        if !enter() {
            return;
        }
        let text = site();
        locked(|table| {
            // Without `raised`, the peak is older than this buffer.
            if !raised {
                keep_peak(table);
            }
            let site = match table.sites.iter().position(|known| *known == text) {
                Some(at) => at,
                None => {
                    table.sites.push(text);
                    table.sites.len() - 1
                }
            };
            if let Some(slot) = table.live.iter_mut().find(|slot| slot.address == 0) {
                *slot = Slot {
                    address: address as usize,
                    bytes: layout.size(),
                    align: layout.align(),
                    site,
                };
            }
            keep_peak(table);
        });
        leave();
    }

    fn untrack(address: *mut u8, layout: Layout) {
        if SITES.load(Relaxed) != 2 || layout.size() < LARGE.load(Relaxed) {
            return;
        }
        if !enter() {
            return;
        }
        locked(|table| {
            keep_peak(table);
            if let Some(slot) = table
                .live
                .iter_mut()
                .find(|slot| slot.address == address as usize)
            {
                *slot = EMPTY;
            }
        });
        leave();
    }

    /// Count new bytes. `true`: they set the peak of the stage.
    fn add(bytes: usize) -> bool {
        let live = LIVE.fetch_add(bytes, Relaxed) + bytes;
        let raised = live > PEAK.load(Relaxed);
        if raised {
            PEAK.fetch_max(live, Relaxed);
            PEAK_MOVED.store(true, Relaxed);
        }
        raised
    }

    // SAFETY: each method passes the request to the system allocator with
    // the same arguments. The counters do not touch the memory.
    unsafe impl GlobalAlloc for Probe {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let address = System.alloc(layout);
            let raised = add(layout.size());
            track(address, layout, raised);
            address
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let address = System.alloc_zeroed(layout);
            let raised = add(layout.size());
            track(address, layout, raised);
            address
        }

        unsafe fn dealloc(&self, address: *mut u8, layout: Layout) {
            untrack(address, layout);
            LIVE.fetch_sub(layout.size(), Relaxed);
            System.dealloc(address, layout);
        }

        unsafe fn realloc(&self, address: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            untrack(address, layout);
            let new = System.realloc(address, layout, new_size);
            let raised = if new_size >= layout.size() {
                add(new_size - layout.size())
            } else {
                LIVE.fetch_sub(layout.size() - new_size, Relaxed);
                false
            };
            if let Ok(layout) = Layout::from_size_align(new_size, layout.align()) {
                track(new, layout, raised);
            }
            new
        }
    }

    /// The live heap bytes.
    pub fn live() -> usize {
        LIVE.load(Relaxed)
    }

    fn setup() -> bool {
        match SITES.load(Relaxed) {
            0 => {
                if let Some(limit) = std::env::var("HALO2_BITZ_MEM_LARGE")
                    .ok()
                    .and_then(|text| text.parse::<usize>().ok())
                {
                    LARGE.store(limit, Relaxed);
                }
                let on = std::env::var_os("HALO2_BITZ_MEM_SITES").is_some();
                SITES.store(if on { 2 } else { 1 }, Relaxed);
                on
            }
            state => state == 2,
        }
    }

    /// The physical footprint of the process now, in bytes. This is the
    /// number that the system limit of a phone reads. Zero on a system
    /// that is not macOS.
    #[cfg(target_os = "macos")]
    fn footprint() -> usize {
        extern "C" {
            fn getpid() -> i32;
            fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
        }
        // `rusage_info_v0`: a UUID of 16 bytes, then ten words of 64
        // bits. The physical footprint is word 9 of the buffer.
        let mut words = [0u64; 12];
        // SAFETY: flavor 0 writes 96 bytes. The buffer holds 96 bytes.
        let status = unsafe { proc_pid_rusage(getpid(), 0, words.as_mut_ptr()) };
        if status == 0 {
            words[9] as usize
        } else {
            0
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn footprint() -> usize {
        0
    }

    fn megabytes(bytes: usize) -> f64 {
        bytes as f64 / 1048576.0
    }

    /// End a stage and start the next stage. Print the memory of the
    /// stage when `HALO2_BITZ_MEM` is set.
    pub fn mark(name: &str) {
        let sites = setup();
        let print = std::env::var_os("HALO2_BITZ_MEM").is_some();
        // Read the table of the peak first. A print allocates, and that
        // can move the peak of the next stage.
        // (bytes, align, count, site) for each site and size.
        let mut rows: Vec<(usize, usize, usize, usize)> = Vec::new();
        let mut texts = Vec::new();
        let entered = sites && enter();
        if entered {
            locked(|table| {
                keep_peak(table);
                if print {
                    for slot in table.peak.iter().filter(|slot| slot.address != 0) {
                        match rows.iter_mut().find(|row| {
                            row.0 == slot.bytes && row.1 == slot.align && row.3 == slot.site
                        }) {
                            Some(row) => row.2 += 1,
                            None => rows.push((slot.bytes, slot.align, 1, slot.site)),
                        }
                    }
                    texts = table.sites.clone();
                }
            });
        }
        let live = LIVE.load(Relaxed);
        let peak = PEAK.swap(live, Relaxed).max(live);
        let top = TOP.fetch_max(peak, Relaxed).max(peak);
        let entry = ENTRY.swap(live, Relaxed);
        if entered {
            // The next stage starts with the buffers that are live now.
            locked(|table| {
                table.peak = table.live;
                PEAK_MOVED.store(false, Relaxed);
            });
        }
        if print {
            eprintln!(
                "mem stage=\"{name}\" entry_mb={:.1} peak_mb={:.1} exit_mb={:.1} top_mb={:.1} footprint_mb={:.1}",
                megabytes(entry),
                megabytes(peak),
                megabytes(live),
                megabytes(top),
                megabytes(footprint()),
            );
        }
        if print && entered {
            rows.sort_by_key(|row| std::cmp::Reverse(row.0 * row.2));
            let large: usize = rows.iter().map(|row| row.0 * row.2).sum();
            eprintln!(
                "mem   at the peak: large buffers {:.1} MB, other {:.1} MB",
                megabytes(large),
                megabytes(peak.saturating_sub(large)),
            );
            for (bytes, align, count, site) in rows {
                eprintln!(
                    "mem   buffer mb={:.1} count={count} each_bytes={bytes} align={align} site={}",
                    megabytes(bytes * count),
                    texts.get(site).map_or("?", |text| text.as_str()),
                );
            }
        }
        // The prints can move the peak. Start the stage after them.
        let live = LIVE.load(Relaxed);
        PEAK.store(live, Relaxed);
        if entered {
            PEAK_MOVED.store(false, Relaxed);
            leave();
        }
    }
}
