//! Compiles one board file repeatedly and prints the best time and the peak heap of one warm
//! compile: `cargo run --release -p normalize --example compile_file -- <file> [<passes>]`. For a
//! profiler on a board of your own. A board inside a project (an ancestor holds `dbt_charts.yml`)
//! compiles with that project's text files beside it.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use normalize::fixtures::host_inputs;
use normalize::{compile, compile_or_refuse, MemoryFiles};
use project::ProjectPath;

/// The system allocator, counting the live bytes and their high-water mark.
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let live = LIVE.fetch_add(layout.size(), Relaxed) + layout.size();
        PEAK.fetch_max(live, Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

fn main() {
    let mut args = std::env::args().skip(1);
    let file = args.next().expect("a board file");
    let passes: usize = args.next().and_then(|n| n.parse().ok()).unwrap_or(20);
    let file = std::path::absolute(&file).expect("a path");
    let root = file.ancestors().skip(1).find(|dir| dir.join("dbt_charts.yml").is_file());
    let mut files = MemoryFiles::default();
    let path = match root {
        Some(root) => {
            load(root, root, &mut files);
            ProjectPath::try_from(file.strip_prefix(root).unwrap().to_str().unwrap()).unwrap()
        }
        None => {
            let path = ProjectPath::try_from("b.yaml").unwrap();
            files.insert(path.clone(), std::fs::read_to_string(&file).expect("readable"));
            path
        }
    };
    let host = host_inputs();
    // The first compile of a process builds the lazily initialized tables; it goes through the
    // other entry point so a profiler collecting `compile` sees warm calls only.
    println!(
        "compiles: {}",
        compile_or_refuse(&files, &path, &host).is_ok()
    );
    let before = LIVE.load(Relaxed);
    PEAK.store(before, Relaxed);
    let compiled = std::hint::black_box(compile(&files, &path, &host));
    let held = LIVE.load(Relaxed) - before;
    drop(compiled);
    let peak = PEAK.load(Relaxed) - before;
    let mut best = f64::MAX;
    for _ in 0..passes {
        let start = Instant::now();
        let _ = std::hint::black_box(compile(&files, &path, &host));
        best = best.min(start.elapsed().as_secs_f64() * 1e3);
    }
    println!(
        "{}: best of {passes} = {best:.2} ms, peak heap {:.1} MiB, {:.1} MiB held by the result",
        file.display(),
        peak as f64 / (1 << 20) as f64,
        held as f64 / (1 << 20) as f64
    );
}

/// Every text file below `dir`, by its path from the project `root`.
fn load(root: &std::path::Path, dir: &std::path::Path, files: &mut MemoryFiles) {
    for entry in std::fs::read_dir(dir).expect("a readable directory").flatten() {
        let path = entry.path();
        if path.is_dir() {
            load(root, &path, files);
        } else if let Ok(text) = std::fs::read_to_string(&path) {
            let rel = path.strip_prefix(root).unwrap().to_str().unwrap();
            files.insert(ProjectPath::try_from(rel).unwrap(), text);
        }
    }
}
