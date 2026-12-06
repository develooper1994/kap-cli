//! ZIP archives of statement XLS files.

use crate::{statement::parse_statement, ParseError};
use kapetl_types::ParsedStatement;
use regex::Regex;
use std::io::{Cursor, Read, Seek};
use std::path::Path;
use std::sync::LazyLock;

/// `(stock_code, disclosure_index, year, period, xls_bytes)`.
pub type ArchiveEntry = (String, i64, i64, i64, Vec<u8>);

static ARCHIVE_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?P<code>[^/_]+)_(?P<index>\d+)_(?P<year>\d{4})_(?P<period>\d)\.xls$").unwrap()
});

const CP437_HIGH: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";

/// Decode a ZIP member name that KAP stores as UTF-8 without the UTF-8 flag.
///
/// `raw` is the stored byte name. If it is valid UTF-8 it is returned as such (this covers both
/// flagged names and KAP's unflagged ones); otherwise it is decoded as cp437, like Python's
/// `zipfile` does for unflagged names.
pub fn zip_name(raw: &[u8]) -> String {
    match std::str::from_utf8(raw) {
        Ok(s) => s.to_string(),
        Err(_) => {
            let high: Vec<char> = CP437_HIGH.chars().collect();
            raw.iter()
                .map(|&b| {
                    if b < 0x80 {
                        b as char
                    } else {
                        high[(b - 0x80) as usize]
                    }
                })
                .collect()
        }
    }
}

fn match_name(name: &str) -> Option<(String, i64, i64, i64)> {
    let m = ARCHIVE_NAME.captures(name)?;
    Some((
        m["code"].to_string(),
        m["index"].parse().ok()?,
        m["year"].parse().ok()?,
        m["period"].parse().ok()?,
    ))
}

/// All statement files of a KAP ZIP, decompressed (Python `iter_statement_archive`).
///
/// Holds every file in memory; for large market archives prefer [`StatementArchive`].
pub fn iter_statement_archive<R: Read + Seek>(reader: R) -> Result<Vec<ArchiveEntry>, ParseError> {
    let mut zip = zip::ZipArchive::new(reader)?;
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let name = zip_name(zip.by_index_raw(i)?.name_raw());
        if let Some((code, index, year, period)) = match_name(&name) {
            let mut file = zip.by_index(i)?;
            let mut data = Vec::with_capacity(file.size() as usize);
            file.read_to_end(&mut data)?;
            out.push((code, index, year, period, data));
        }
    }
    Ok(out)
}

/// Convenience: [`iter_statement_archive`] on a file path.
pub fn read_statement_archive(path: impl AsRef<Path>) -> Result<Vec<ArchiveEntry>, ParseError> {
    iter_statement_archive(std::fs::File::open(path)?)
}

/// One statement file inside a [`StatementArchive`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveMember {
    /// Decoded member name.
    pub name: String,
    pub code: String,
    pub index: i64,
    pub year: i64,
    pub period: i64,
    position: usize,
}

/// A KAP statement ZIP held in memory. `Sync`, so members can be decompressed and parsed in
/// parallel:
///
/// ```ignore
/// let archive = StatementArchive::open("market.zip")?;
/// let parsed: Vec<_> = archive.members().par_iter()
///     .map(|m| (m.code.clone(), archive.parse(m)))
///     .collect();
/// ```
pub struct StatementArchive {
    data: Vec<u8>,
    members: Vec<ArchiveMember>,
}

impl StatementArchive {
    /// Read a ZIP file and list its statement members (nothing is decompressed yet).
    pub fn open(path: impl AsRef<Path>) -> Result<Self, ParseError> {
        Self::from_bytes(std::fs::read(path)?)
    }

    /// Same as [`open`](Self::open) for ZIP bytes already in memory.
    pub fn from_bytes(data: Vec<u8>) -> Result<Self, ParseError> {
        let mut zip = zip::ZipArchive::new(Cursor::new(&data[..]))?;
        let mut members = Vec::new();
        for position in 0..zip.len() {
            let name = zip_name(zip.by_index_raw(position)?.name_raw());
            if let Some((code, index, year, period)) = match_name(&name) {
                members.push(ArchiveMember {
                    name,
                    code,
                    index,
                    year,
                    period,
                    position,
                });
            }
        }
        Ok(Self { data, members })
    }

    /// Statement members in archive order.
    pub fn members(&self) -> &[ArchiveMember] {
        &self.members
    }

    /// Decompress one member.
    pub fn read(&self, member: &ArchiveMember) -> Result<Vec<u8>, ParseError> {
        let mut zip = zip::ZipArchive::new(Cursor::new(&self.data[..]))?;
        let mut file = zip.by_index(member.position)?;
        let mut out = Vec::with_capacity(file.size() as usize);
        file.read_to_end(&mut out)?;
        Ok(out)
    }

    /// Decompress and parse one member.
    pub fn parse(&self, member: &ArchiveMember) -> Result<ParsedStatement, ParseError> {
        Ok(parse_statement(&self.read(member)?))
    }
}
