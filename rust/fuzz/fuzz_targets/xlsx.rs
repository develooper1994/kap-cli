//! XLSX exports (index lists, compareItems): zip + XML from the network.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = kapetl_parse::read_xlsx_rows(data);
    let _ = kapetl_parse::parse_group_list(data);
    let _ = kapetl_parse::parse_item_export(data, None);
});
