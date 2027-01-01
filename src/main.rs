//! Entry point for the `vargo` CLI driver and `RUSTC_WRAPPER` interceptor.

use std::process;
use vargo::{cli, wrapper};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        cli::print_usage();
        process::exit(0);
    }

    let is_wrapper = std::env::var("VARGO_WRAPPER_MODE").ok().as_deref() == Some("1")
        || wrapper::is_rustc_arg(&args[1]);
    if is_wrapper {
        let code = wrapper::run_wrapper(&args[1], &args[2..]);
        process::exit(code);
    }

    let code = cli::run_cli(&args[1..]);
    process::exit(code);
}
