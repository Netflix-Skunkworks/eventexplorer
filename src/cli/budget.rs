// Copyright 2026 Netflix, Inc.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Heap budget for `elog_cli`. [`BudgetAlloc`] wraps the system allocator,
//! counts live heap bytes, and exits the process with a message once a
//! request would take the total past the budget, so an oversized capture
//! set fails fast instead of pushing the machine into the OOM killer.
//! Only the `elog_cli` binary installs it as `#[global_allocator]`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Exit status when the heap budget is exceeded.
pub const BUDGET_EXIT_CODE: i32 = 3;

/// Environment variable that sets the budget when `--max-mem` is absent.
pub const MAX_MEM_ENV: &str = "ELOG_CLI_MAX_MEM";

static IN_USE: AtomicUsize = AtomicUsize::new(0);
static LIMIT: AtomicUsize = AtomicUsize::new(0);
static SOURCE: AtomicUsize = AtomicUsize::new(0);

const SOURCES: [&str; 4] = [
    "",
    "half of available memory at start",
    "--max-mem",
    "ELOG_CLI_MAX_MEM",
];

/// Where the active budget came from, for the exit message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetSource {
    Default = 1,
    Flag = 2,
    Env = 3,
}

/// The system allocator plus a live-byte count checked against the budget.
pub struct BudgetAlloc;

unsafe impl GlobalAlloc for BudgetAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        reserve(layout.size());
        let p = unsafe { System.alloc(layout) };
        if p.is_null() {
            IN_USE.fetch_sub(layout.size(), Ordering::Relaxed);
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        reserve(layout.size());
        let p = unsafe { System.alloc_zeroed(layout) };
        if p.is_null() {
            IN_USE.fetch_sub(layout.size(), Ordering::Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        IN_USE.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let old = layout.size();
        if new_size > old {
            reserve(new_size - old);
        }
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if p.is_null() {
            if new_size > old {
                IN_USE.fetch_sub(new_size - old, Ordering::Relaxed);
            }
        } else if new_size < old {
            IN_USE.fetch_sub(old - new_size, Ordering::Relaxed);
        }
        p
    }
}

#[inline]
fn reserve(size: usize) {
    let now = IN_USE.fetch_add(size, Ordering::Relaxed) + size;
    let limit = LIMIT.load(Ordering::Relaxed);
    if limit != 0 && now > limit {
        over_budget(now, limit);
    }
}

#[cold]
fn over_budget(now: usize, limit: usize) -> ! {
    let mut buf = MsgBuf::default();
    buf.push(b"\nelog_cli: out of memory budget: heap would reach ");
    buf.push_gib(now);
    buf.push(b" GiB, budget ");
    buf.push_gib(limit);
    buf.push(b" GiB (");
    buf.push(SOURCES[SOURCE.load(Ordering::Relaxed).min(SOURCES.len() - 1)].as_bytes());
    buf.push(b").\nPass fewer capture parts, or set the budget with --max-mem <SIZE> or ");
    buf.push(MAX_MEM_ENV.as_bytes());
    buf.push(b"=<SIZE> (e.g. 12G; 0 turns it off).\n");
    buf.write_stderr();
    exit_now(BUDGET_EXIT_CODE)
}

/// A fixed stack buffer for the exit message, which must not allocate.
struct MsgBuf {
    bytes: [u8; 512],
    len: usize,
}

impl Default for MsgBuf {
    fn default() -> Self {
        Self {
            bytes: [0; 512],
            len: 0,
        }
    }
}

impl MsgBuf {
    fn push(&mut self, s: &[u8]) {
        let n = s.len().min(self.bytes.len() - self.len);
        self.bytes[self.len..self.len + n].copy_from_slice(&s[..n]);
        self.len += n;
    }

    /// `bytes` as GiB with one decimal.
    fn push_gib(&mut self, bytes: usize) {
        let tenths = (bytes as u128 * 10 + (1 << 29)) >> 30;
        self.push_u128(tenths / 10);
        self.push(b".");
        self.push(&[b'0' + (tenths % 10) as u8]);
    }

    fn push_u128(&mut self, mut v: u128) {
        let mut digits = [0u8; 40];
        let mut i = digits.len();
        loop {
            i -= 1;
            digits[i] = b'0' + (v % 10) as u8;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        self.push(&digits[i..]);
    }

    #[cfg(unix)]
    fn write_stderr(&self) {
        let mut off = 0;
        while off < self.len {
            let n = unsafe {
                libc::write(
                    libc::STDERR_FILENO,
                    self.bytes[off..].as_ptr().cast(),
                    self.len - off,
                )
            };
            if n <= 0 {
                break;
            }
            off += n as usize;
        }
    }

    #[cfg(not(unix))]
    fn write_stderr(&self) {
        use std::io::Write;
        let _ = std::io::stderr().write_all(&self.bytes[..self.len]);
    }
}

#[cfg(unix)]
fn exit_now(code: i32) -> ! {
    unsafe { libc::_exit(code) }
}

#[cfg(not(unix))]
fn exit_now(code: i32) -> ! {
    std::process::exit(code)
}

/// Live heap bytes counted by [`BudgetAlloc`].
pub fn heap_in_use() -> usize {
    IN_USE.load(Ordering::Relaxed)
}

/// Set the budget in bytes; `0` turns the check off.
pub fn set_budget(bytes: usize, source: BudgetSource) {
    SOURCE.store(source as usize, Ordering::Relaxed);
    LIMIT.store(bytes, Ordering::Relaxed);
}

/// Parse a size such as `12G`, `512M`, `1.5GiB` or a plain byte count.
pub fn parse_size(s: &str) -> Option<usize> {
    let t = s.trim();
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(t.len());
    let (num, unit) = t.split_at(split);
    let value: f64 = num.parse().ok()?;
    let mult: f64 = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 1.0,
        "k" | "kb" | "kib" => 1024.0,
        "m" | "mb" | "mib" => 1024.0 * 1024.0,
        "g" | "gb" | "gib" => 1024.0 * 1024.0 * 1024.0,
        "t" | "tb" | "tib" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    let bytes = value * mult;
    (bytes.is_finite() && bytes >= 0.0).then_some(bytes as usize)
}

/// Half of the memory this process can still get: `MemAvailable`, capped
/// by the cgroup's `memory.max` headroom when one is set. `None` when
/// neither can be read (non-Linux), which leaves the check off.
pub fn default_budget() -> Option<usize> {
    let avail = [mem_available(), cgroup_headroom()]
        .into_iter()
        .flatten()
        .min()?;
    Some(avail / 2)
}

fn mem_available() -> Option<usize> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = text.lines().find(|l| l.starts_with("MemAvailable:"))?;
    let kib: usize = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib * 1024)
}

fn cgroup_headroom() -> Option<usize> {
    let text = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    let rel = text.lines().find_map(|l| l.strip_prefix("0::"))?;
    let dir = std::path::Path::new("/sys/fs/cgroup").join(rel.trim_start_matches('/'));
    let read = |name: &str| -> Option<usize> {
        std::fs::read_to_string(dir.join(name))
            .ok()?
            .trim()
            .parse()
            .ok()
    };
    let max = read("memory.max")?;
    let current = read("memory.current").unwrap_or(0);
    Some(max.saturating_sub(current))
}

/// Remove `--max-mem <SIZE>` / `--max-mem=<SIZE>` from `args` and install
/// the budget it names, else the one in `ELOG_CLI_MAX_MEM`, else
/// [`default_budget`]. Returns an error message for an unparseable size.
pub fn configure_from_args(args: &mut Vec<String>) -> Result<(), String> {
    let mut flag: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--max-mem" {
            if i + 1 >= args.len() {
                return Err("--max-mem needs a size, e.g. --max-mem 12G".into());
            }
            flag = Some(args.remove(i + 1));
            args.remove(i);
        } else if let Some(v) = args[i].strip_prefix("--max-mem=") {
            flag = Some(v.to_string());
            args.remove(i);
        } else {
            i += 1;
        }
    }
    let (text, source) = match flag {
        Some(v) => (Some(v), BudgetSource::Flag),
        None => (std::env::var(MAX_MEM_ENV).ok(), BudgetSource::Env),
    };
    match text {
        Some(v) => {
            let bytes = parse_size(&v).ok_or_else(|| {
                format!("invalid memory size {v:?} (use e.g. 12G, 512M, or 0 to turn off)")
            })?;
            set_budget(bytes, source);
        }
        None => {
            if let Some(bytes) = default_budget() {
                set_budget(bytes, BudgetSource::Default);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sizes() {
        assert_eq!(parse_size("0"), Some(0));
        assert_eq!(parse_size("4096"), Some(4096));
        assert_eq!(parse_size("512M"), Some(512 << 20));
        assert_eq!(parse_size("12G"), Some(12 << 30));
        assert_eq!(parse_size("1.5GiB"), Some(3 << 29));
        assert_eq!(parse_size("2 gb"), Some(2 << 30));
        assert_eq!(parse_size("x"), None);
        assert_eq!(parse_size("5Q"), None);
    }

    #[test]
    fn strips_flag_forms() {
        let mut a: Vec<String> = ["elog_cli", "x.elog", "--max-mem", "0", "stats"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        configure_from_args(&mut a).unwrap();
        assert_eq!(a, ["elog_cli", "x.elog", "stats"]);
        let mut b: Vec<String> = ["elog_cli", "--max-mem=0", "x.elog"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        configure_from_args(&mut b).unwrap();
        assert_eq!(b, ["elog_cli", "x.elog"]);
        let mut c: Vec<String> = ["elog_cli", "--max-mem", "lots"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(configure_from_args(&mut c).is_err());
    }

    #[test]
    fn formats_gib_without_allocating() {
        let mut b = MsgBuf::default();
        b.push_gib(3 << 29);
        assert_eq!(&b.bytes[..b.len], b"1.5");
    }
}
