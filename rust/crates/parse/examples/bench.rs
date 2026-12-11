//! `cargo run -p kapetl-parse --release --example bench [N]` - parses the fixtures N times
//! (single thread) and prints ms per file.

use std::time::Instant;

#[expect(clippy::cast_precision_loss, reason = "timing output")]
fn main() {
    let n: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(50);
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/data/");
    for name in ["asels.xls", "ulufa.xls"] {
        let bytes = std::fs::read(format!("{dir}{name}")).unwrap();
        let _ = kapetl_parse::parse_statement(&bytes);
        let start = Instant::now();
        let mut rows = 0;
        for _ in 0..n {
            rows += kapetl_parse::parse_statement(&bytes).rows.len();
        }
        let per = start.elapsed().as_secs_f64() * 1000.0 / n as f64;
        println!(
            "{name}: {} KB, {} rows/file, {per:.2} ms/file ({:.0} MB/s)",
            bytes.len() / 1024,
            rows / n,
            bytes.len() as f64 / 1e6 / (per / 1000.0)
        );
    }
}
