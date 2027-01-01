#![no_main]

use libfuzzer_sys::fuzz_target;
use vargo::cas::depfile::parse_depfile_bytes;

fuzz_target!(|data: &[u8]| {
    let _ = parse_depfile_bytes(data);
});
