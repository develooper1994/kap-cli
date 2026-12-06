//! Page and value parsers: sector tree payload, search page, dates, numbers, scales.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let _ = kapetl_parse::parse_sector_tree(&text);
    let _ = kapetl_parse::parse_search_page(&text);
    let _ = kapetl_parse::kap_datetime(Some(&text));
    let _ = kapetl_parse::tr_number(&text);
    let _ = kapetl_parse::scale_of(&text);
});
