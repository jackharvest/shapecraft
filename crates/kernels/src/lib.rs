//! The one place an app picks its geometry kernel.
//!
//! Everything above the kernel (engine, UI, MCP, file formats) talks to `dyn Kernel` only, so the kernel is chosen
//! once, at startup: `--kernel NAME` on the command line, else `SHAPECRAFT_KERNEL=NAME`, else the default (OCCT when
//! this build has it, the pure-Rust kernel otherwise).
//!
//! - `occt`: Open CASCADE, the full modeler (needs the `occt` feature, on by default).
//! - `rust`: the pure-Rust kernel (on Arris); what it does and doesn't yet is its `Kernel::support` table.
//!
//! `cargo run --release -p shapecraft-kernels --example speed` times the same work on every kernel side by side.

use std::sync::Arc;

use shapecraft_kernel::Kernel;

/// The kernels this build can run, default first.
pub fn names() -> &'static [&'static str] {
    if cfg!(feature = "occt") { &["occt", "rust"] } else { &["rust"] }
}

/// A kernel by name.
pub fn make(name: &str) -> Result<Arc<dyn Kernel>, String> {
    match name.trim().to_ascii_lowercase().as_str() {
        #[cfg(feature = "occt")]
        "occt" | "opencascade" => Ok(Arc::new(shapecraft_kernel_occt::OcctKernel::new())),
        "rust" => Ok(Arc::new(shapecraft_kernel_rs::RustKernel::new())),
        other => Err(format!("no kernel called \"{other}\" in this build (it has: {})", names().join(", "))),
    }
}

/// The kernel a process was asked for: `--kernel NAME` (or `--kernel=NAME`) in `args`, else `SHAPECRAFT_KERNEL`,
/// else the default.
pub fn chosen(args: &[String]) -> Result<Arc<dyn Kernel>, String> {
    make(&chosen_name(args, std::env::var("SHAPECRAFT_KERNEL").ok()))
}

fn chosen_name(args: &[String], env: Option<String>) -> String {
    let flag = args.iter().position(|a| a == "--kernel").and_then(|i| args.get(i + 1)).cloned();
    let inline = args.iter().find_map(|a| a.strip_prefix("--kernel=").map(str::to_string));
    flag.or(inline).or(env.filter(|v| !v.trim().is_empty())).unwrap_or_else(|| names()[0].to_string())
}

/// `args` without `--kernel NAME` / `--kernel=NAME`, for apps that read their other arguments by position.
pub fn strip_kernel_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut skip = false;
    for a in args {
        if skip {
            skip = false;
        } else if a == "--kernel" {
            skip = true;
        } else if !a.starts_with("--kernel=") {
            out.push(a.clone());
        }
    }
    out
}

#[cfg(feature = "occt")]
pub use shapecraft_kernel_occt::Busy;

/// Counts one thread's kernel work until dropped; made by [`busy`]. Nothing to count without OCCT.
#[cfg(not(feature = "occt"))]
#[must_use = "the work counts only while this is alive"]
#[derive(Debug)]
pub struct Busy(());

/// Take it before starting a thread that works in the kernel, and drop it when the thread is done there: until then
/// [`finish_process`] ends the process without its exit handlers.
pub fn busy() -> Busy {
    #[cfg(feature = "occt")]
    return shapecraft_kernel_occt::busy();
    #[cfg(not(feature = "occt"))]
    Busy(())
}

/// Waits until no [`Busy`] is alive, at most `limit`. Returns whether it came to that.
pub fn wait_idle(limit: std::time::Duration) -> bool {
    #[cfg(feature = "occt")]
    return shapecraft_kernel_occt::wait_idle(limit);
    #[cfg(not(feature = "occt"))]
    {
        let _ = limit;
        true
    }
}

/// Call last in `main`: lets the kernel end the process safely (OCCT can't be torn down under a measurement or a
/// [`Busy`] thread that is still running). Returns when there's nothing to do.
pub fn finish_process(code: i32) {
    #[cfg(feature = "occt")]
    shapecraft_kernel_occt::finish_process(code);
    #[cfg(not(feature = "occt"))]
    let _ = code;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn the_flag_beats_the_environment_and_the_default() {
        assert_eq!(chosen_name(&s(&["run", "x.jsonl", "--kernel", "rust"]), Some("occt".into())), "rust");
        assert_eq!(chosen_name(&s(&["--kernel=rust"]), None), "rust");
        assert_eq!(chosen_name(&s(&["run"]), Some("rust".into())), "rust");
        assert_eq!(chosen_name(&s(&["run"]), None), names()[0]);
        assert_eq!(strip_kernel_args(&s(&["run", "--kernel", "rust", "a", "--kernel=occt", "b"])), s(&["run", "a", "b"]));
    }

    #[test]
    fn the_rust_kernel_is_always_there() {
        assert_eq!(make("rust").unwrap().name(), "rust");
    }

    /// Every kernel answers to the name it's picked by: the app compares the two to tell the default kernel (real
    /// projects folder, no restart note) from a trial one.
    #[test]
    fn kernels_go_by_the_names_they_are_made_from() {
        for n in names() {
            assert_eq!(make(n).unwrap().name(), *n);
        }
        assert!(make("acis").err().is_some_and(|e| e.contains("rust")));
    }
}
