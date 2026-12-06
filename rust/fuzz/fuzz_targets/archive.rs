//! ZIP archives of statements: broken containers must give errors, not panics.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(archive) = kapetl_parse::StatementArchive::from_bytes(data.to_vec()) {
        for member in archive.members().iter().take(8) {
            let _ = archive.parse(member);
        }
    }
    let _ = kapetl_parse::iter_statement_archive(std::io::Cursor::new(data));
});
