//! The serialized Java byte[] wrapper around downloaded files.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(payload) = kapetl_net::unwrap_java_bytes(data) {
        assert!(payload.len() <= data.len());
    }
});
