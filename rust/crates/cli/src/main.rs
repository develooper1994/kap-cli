//! `kapetl` binary: see [`kapetl::cli`].

// Archive loads allocate and free millions of small strings; mimalloc made them ~6%
// faster than the system allocator (PROFILING.md).
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> std::process::ExitCode {
    std::process::ExitCode::from(kapetl::cli::main_from(std::env::args_os()))
}
