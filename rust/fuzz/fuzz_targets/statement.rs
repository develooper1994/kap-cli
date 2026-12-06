//! Statement files are HTML from the network: the parser must never panic or hang.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let parsed = kapetl_parse::parse_statement(data);
    for row in &parsed.rows {
        assert!(!row.kind.is_empty());
    }
});
