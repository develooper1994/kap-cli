//! `kapetl` binary: see [`kapetl::cli`].

fn main() -> std::process::ExitCode {
    std::process::ExitCode::from(kapetl::cli::main_from(std::env::args_os()))
}
