#![no_main]

use libfuzzer_sys::fuzz_target;
use vargo::cas::manifest::parse_manifest_bytes;

fuzz_target!(|data: &[u8]| {
    let _ = parse_manifest_bytes(data);
});
