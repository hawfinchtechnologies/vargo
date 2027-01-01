#![no_main]

use libfuzzer_sys::fuzz_target;
use vargo::cli::parse_args;

fuzz_target!(|data: &[u8]| {
    let args: Vec<String> = data
        .split(|&b| b == b'\n')
        .take(64)
        .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
        .collect();
    let _ = parse_args(&args);
});
