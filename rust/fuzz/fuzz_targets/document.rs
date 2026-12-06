//! Attachment analysis: PDF, office, image and text files of unknown origin.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let result = kapetl_documents::analyse(data, Some("file.pdf"), None, None, false, 20_000);
    assert!(result.text.chars().count() <= 20_000);
    let _ = kapetl_documents::sniff(data, None);
    let _ = kapetl_documents::pdf_info(data);
});
