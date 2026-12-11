use crate::client::KapError;

// KAP's file/download returns the file as a serialized Java `byte[]`
// (java.io.ObjectOutputStream). Constants from the Java Object Serialization
// Specification, chapter 6.
const STREAM_MAGIC: u16 = 0xACED;
const STREAM_VERSION: u16 = 5;
const TC_NULL: u8 = 0x70;
const TC_CLASSDESC: u8 = 0x72;
const TC_ENDBLOCKDATA: u8 = 0x78;
const TC_ARRAY: u8 = 0x75;
const BYTE_ARRAY_CLASS: &str = "[B";

fn unsupported(reason: &str) -> KapError {
    KapError::new(format!(
        "KAP returned an unsupported file wrapper ({reason})."
    ))
}

/// Return the payload of a serialized Java `byte[]`; other content is passed through
/// unchanged (no copy).
///
/// Layout: magic, version, `TC_ARRAY`, `TC_CLASSDESC`, class name (`"[B"`),
/// serialVersionUID (8 bytes), flags (1), field count (2), `TC_ENDBLOCKDATA`,
/// superclass `TC_NULL`, element count (4, big endian), then the bytes.
///
/// Content shorter than 4 bytes or not starting with the stream magic is returned as is.
/// A malformed header or a length that does not match the remaining bytes is a [`KapError`].
pub fn unwrap_java_bytes(content: &[u8]) -> Result<&[u8], KapError> {
    if content.len() < 4 || u16::from_be_bytes([content[0], content[1]]) != STREAM_MAGIC {
        return Ok(content);
    }
    let byte = |p: usize| {
        content
            .get(p)
            .copied()
            .ok_or_else(|| unsupported("truncated"))
    };
    let u16_at =
        |p: usize| -> Result<u16, KapError> { Ok(u16::from_be_bytes([byte(p)?, byte(p + 1)?])) };

    if u16_at(2)? != STREAM_VERSION {
        return Err(unsupported("version"));
    }
    let mut pos = 4;
    if byte(pos)? != TC_ARRAY || byte(pos + 1)? != TC_CLASSDESC {
        return Err(unsupported("not an array"));
    }
    pos += 2;
    let name_length = u16_at(pos)? as usize;
    pos += 2;
    let name = content
        .get(pos..pos + name_length)
        .ok_or_else(|| unsupported("truncated"))?;
    let name = std::str::from_utf8(name).map_err(|_| unsupported("invalid class name"))?;
    pos += name_length;
    if name != BYTE_ARRAY_CLASS {
        return Err(unsupported(&format!("array of {name}")));
    }
    pos += 8 + 1; // serialVersionUID, flags
    let fields = u16_at(pos)?;
    pos += 2;
    if fields != 0 || byte(pos)? != TC_ENDBLOCKDATA || byte(pos + 1)? != TC_NULL {
        return Err(unsupported("class description"));
    }
    pos += 2;
    let header = content
        .get(pos..pos + 4)
        .ok_or_else(|| unsupported("truncated header"))?;
    let length = i32::from_be_bytes([header[0], header[1], header[2], header[3]]);
    pos += 4;
    if i64::try_from(content.len() - pos).ok() != Some(i64::from(length)) {
        return Err(KapError::new("KAP returned an invalid file length."));
    }
    Ok(&content[pos..])
}
