//! Byte-exact incremental-update writer (ISO 32000-1 §7.5.6).
//!
//! The original file is never re-serialised: new and changed objects are
//! appended after the last `%%EOF`, followed by a cross-reference section
//! whose `/Prev` points at the previous one. If the previous section was a
//! cross-reference *stream*, a stream is written again, otherwise a classic
//! `xref` table is used, so the file keeps a consistent structure.

use std::collections::BTreeMap;
use std::io::Write;

use lopdf::{Dictionary, Object, ObjectId, StringFormat};

use crate::error::{Result, SignerError};

/// Width of the `/ByteRange` placeholder. Large enough for four 10-digit offsets.
const BYTE_RANGE_PLACEHOLDER_LEN: usize = 48;

/// Offsets of the signature placeholders inside the written buffer.
#[derive(Debug, Clone, Copy)]
pub struct SigPlaceholders {
    /// Offset of the `[` that starts the ByteRange array.
    pub byte_range_offset: usize,
    /// Offset of the `<` that starts the Contents hex string.
    pub contents_start: usize,
    /// Offset one past the `>` that ends the Contents hex string.
    pub contents_end: usize,
}

impl SigPlaceholders {
    /// The four ByteRange values for a file of `total_len` bytes.
    pub fn byte_range(&self, total_len: usize) -> [usize; 4] {
        [
            0,
            self.contents_start,
            self.contents_end,
            total_len - self.contents_end,
        ]
    }
}

/// The signature dictionary to write, with its placeholders.
pub struct SigDictSpec {
    pub id: ObjectId,
    /// Every entry except /ByteRange and /Contents.
    pub entries: Dictionary,
    /// Number of *bytes* reserved for the DER CMS blob (hex doubles it).
    pub contents_len: usize,
}

/// Information carried into the new trailer.
pub struct TrailerInfo {
    pub size: u32,
    pub root: ObjectId,
    pub info: Option<Object>,
    pub id: Option<Object>,
}

/// Locate the byte offset recorded after the final `startxref` keyword.
pub fn last_startxref(bytes: &[u8]) -> Result<usize> {
    let tail_start = bytes.len().saturating_sub(4096);
    let tail = &bytes[tail_start..];
    let pos = rfind(tail, b"startxref")
        .ok_or_else(|| SignerError::InvalidPdf("no startxref keyword found".into()))?;
    let after = &tail[pos + b"startxref".len()..];
    let digits: String = after
        .iter()
        .skip_while(|b| b.is_ascii_whitespace())
        .take_while(|b| b.is_ascii_digit())
        .map(|&b| b as char)
        .collect();
    digits
        .parse()
        .map_err(|_| SignerError::InvalidPdf("malformed startxref offset".into()))
}

/// Whether the cross-reference section at `offset` is a stream (vs. a classic table).
pub fn xref_is_stream(bytes: &[u8], offset: usize) -> bool {
    let rest = bytes.get(offset..).unwrap_or_default();
    let trimmed: &[u8] = {
        let skip = rest.iter().take_while(|b| b.is_ascii_whitespace()).count();
        &rest[skip..]
    };
    !trimmed.starts_with(b"xref")
}

fn rfind(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).rposition(|w| w == needle)
}

/// Build an incremental update. Returns the full file and the placeholder offsets.
pub fn write_update(
    original: &[u8],
    objects: &BTreeMap<ObjectId, Object>,
    sig: &SigDictSpec,
    trailer: &TrailerInfo,
) -> Result<(Vec<u8>, SigPlaceholders)> {
    let prev_xref = last_startxref(original)?;
    let use_stream = xref_is_stream(original, prev_xref);

    let mut buf = Vec::with_capacity(original.len() + 64 * 1024);
    buf.extend_from_slice(original);
    if buf.last() != Some(&b'\n') {
        buf.push(b'\n');
    }

    let mut offsets: BTreeMap<ObjectId, usize> = BTreeMap::new();
    // The signature dictionary goes first so it is easy to find when debugging.
    offsets.insert(sig.id, buf.len());
    let placeholders = write_sig_dict(&mut buf, sig);

    for (id, obj) in objects {
        offsets.insert(*id, buf.len());
        writeln!(buf, "{} {} obj", id.0, id.1)?;
        serialize(&mut buf, obj);
        buf.extend_from_slice(b"\nendobj\n");
    }

    let mut size = trailer.size;
    let xref_offset = buf.len();
    if use_stream {
        // The xref stream needs an object number of its own.
        let xref_id: ObjectId = (size, 0);
        size += 1;
        offsets.insert(xref_id, xref_offset);
        let max_off = offsets.values().copied().max().unwrap_or(0);
        let off_width: usize = if max_off <= u32::MAX as usize { 4 } else { 8 };

        let mut data = Vec::new();
        let mut index = Vec::new();
        for (start, run) in runs(&offsets) {
            index.push(Object::Integer(i64::from(start)));
            index.push(Object::Integer(run.len() as i64));
            for (id, off) in run {
                data.push(1u8);
                data.extend_from_slice(&(off as u64).to_be_bytes()[8 - off_width..]);
                data.extend_from_slice(&(id.1).to_be_bytes());
            }
        }
        let mut dict = trailer_dict(trailer, size, prev_xref);
        dict.set("Type", Object::Name(b"XRef".to_vec()));
        dict.set(
            "W",
            Object::Array(vec![1.into(), (off_width as i64).into(), 2.into()]),
        );
        dict.set("Index", Object::Array(index));
        dict.set("Length", Object::Integer(data.len() as i64));
        writeln!(buf, "{} {} obj", xref_id.0, xref_id.1)?;
        serialize(&mut buf, &Object::Dictionary(dict));
        buf.extend_from_slice(b"\nstream\n");
        buf.extend_from_slice(&data);
        buf.extend_from_slice(b"\nendstream\nendobj\n");
    } else {
        buf.extend_from_slice(b"xref\n");
        for (start, run) in runs(&offsets) {
            writeln!(buf, "{} {}", start, run.len())?;
            for (id, off) in run {
                write!(buf, "{:010} {:05} n\r\n", off, id.1)?;
            }
        }
        buf.extend_from_slice(b"trailer\n");
        serialize(
            &mut buf,
            &Object::Dictionary(trailer_dict(trailer, size, prev_xref)),
        );
        buf.push(b'\n');
    }
    write!(buf, "startxref\n{xref_offset}\n%%EOF\n")?;

    Ok((buf, placeholders))
}

fn trailer_dict(t: &TrailerInfo, size: u32, prev: usize) -> Dictionary {
    let mut d = Dictionary::new();
    d.set("Size", Object::Integer(i64::from(size)));
    d.set("Root", Object::Reference(t.root));
    if let Some(info) = &t.info {
        d.set("Info", info.clone());
    }
    if let Some(id) = &t.id {
        d.set("ID", id.clone());
    }
    d.set("Prev", Object::Integer(prev as i64));
    d
}

/// Group object ids into runs of consecutive object numbers.
fn runs(offsets: &BTreeMap<ObjectId, usize>) -> Vec<(u32, Vec<(ObjectId, usize)>)> {
    let mut out: Vec<(u32, Vec<(ObjectId, usize)>)> = Vec::new();
    for (&id, &off) in offsets {
        match out.last_mut() {
            Some((start, run)) if *start + run.len() as u32 == id.0 => run.push((id, off)),
            _ => out.push((id.0, vec![(id, off)])),
        }
    }
    out
}

fn write_sig_dict(buf: &mut Vec<u8>, sig: &SigDictSpec) -> SigPlaceholders {
    let _ = write!(buf, "{} {} obj\n<<", sig.id.0, sig.id.1);
    for (k, v) in sig.entries.iter() {
        buf.push(b'/');
        write_name_bytes(buf, k);
        buf.push(b' ');
        serialize(buf, v);
    }
    buf.extend_from_slice(b"/ByteRange ");
    let byte_range_offset = buf.len();
    buf.extend(std::iter::repeat_n(b' ', BYTE_RANGE_PLACEHOLDER_LEN));
    buf.extend_from_slice(b"\n/Contents ");
    let contents_start = buf.len();
    buf.push(b'<');
    buf.extend(std::iter::repeat_n(b'0', sig.contents_len * 2));
    buf.push(b'>');
    let contents_end = buf.len();
    buf.extend_from_slice(b">>\nendobj\n");
    SigPlaceholders {
        byte_range_offset,
        contents_start,
        contents_end,
    }
}

/// Write the final ByteRange into its placeholder.
pub fn patch_byte_range(buf: &mut [u8], ph: &SigPlaceholders, br: [usize; 4]) -> Result<()> {
    let text = format!("[{} {} {} {}]", br[0], br[1], br[2], br[3]);
    if text.len() > BYTE_RANGE_PLACEHOLDER_LEN {
        return Err(SignerError::Signing(
            "file too large for ByteRange placeholder".into(),
        ));
    }
    let slot = &mut buf[ph.byte_range_offset..ph.byte_range_offset + BYTE_RANGE_PLACEHOLDER_LEN];
    slot.fill(b' ');
    slot[..text.len()].copy_from_slice(text.as_bytes());
    Ok(())
}

/// Serialise a lopdf object to PDF syntax with correct escaping.
pub fn serialize(buf: &mut Vec<u8>, obj: &Object) {
    match obj {
        Object::Null => buf.extend_from_slice(b"null"),
        Object::Boolean(b) => buf.extend_from_slice(if *b { b"true" } else { b"false" }),
        Object::Integer(i) => {
            let _ = write!(buf, "{i}");
        }
        // Rust's float Display is the shortest round-trip form and never uses
        // exponent notation, so re-parsed values are bit-identical.
        Object::Real(f) => {
            let f = if f.is_finite() { *f } else { 0.0 };
            let _ = write!(buf, "{f}");
        }
        Object::Name(n) => {
            buf.push(b'/');
            write_name_bytes(buf, n);
        }
        Object::String(s, fmt) => match fmt {
            StringFormat::Hexadecimal => {
                buf.push(b'<');
                for b in s {
                    let _ = write!(buf, "{b:02X}");
                }
                buf.push(b'>');
            }
            StringFormat::Literal => {
                buf.push(b'(');
                for &b in s {
                    match b {
                        b'(' | b')' | b'\\' => {
                            buf.push(b'\\');
                            buf.push(b);
                        }
                        b'\r' => buf.extend_from_slice(b"\\r"),
                        b'\n' => buf.extend_from_slice(b"\\n"),
                        _ => buf.push(b),
                    }
                }
                buf.push(b')');
            }
        },
        Object::Array(items) => {
            buf.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    buf.push(b' ');
                }
                serialize(buf, item);
            }
            buf.push(b']');
        }
        Object::Dictionary(d) => {
            buf.extend_from_slice(b"<<");
            for (k, v) in d.iter() {
                buf.push(b'/');
                write_name_bytes(buf, k);
                buf.push(b' ');
                serialize(buf, v);
            }
            buf.extend_from_slice(b">>");
        }
        Object::Stream(s) => {
            let mut dict = s.dict.clone();
            dict.set("Length", Object::Integer(s.content.len() as i64));
            serialize(buf, &Object::Dictionary(dict));
            buf.extend_from_slice(b"\nstream\n");
            buf.extend_from_slice(&s.content);
            buf.extend_from_slice(b"\nendstream");
        }
        Object::Reference(id) => {
            let _ = write!(buf, "{} {} R", id.0, id.1);
        }
    }
}

/// Format a real without exponent notation (PDF does not allow it).
pub fn write_real(buf: &mut Vec<u8>, v: f64) {
    let v = if v.is_finite() { v } else { 0.0 };
    let mut s = format!("{v:.4}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        s = "0".into();
    }
    buf.extend_from_slice(s.as_bytes());
}

fn write_name_bytes(buf: &mut Vec<u8>, name: &[u8]) {
    for &b in name {
        let regular = b.is_ascii_graphic()
            && !matches!(
                b,
                b'#' | b'/' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'%'
            );
        if regular {
            buf.push(b);
        } else {
            let _ = write!(buf, "#{b:02X}");
        }
    }
}

/// Encode a text string (ISO 32000-1 §7.9.2.2): PDFDocEncoding when the text is
/// printable ASCII, UTF-16BE with a byte-order mark otherwise.
pub fn text_string(s: &str) -> Object {
    if s.chars().all(|c| (' '..='~').contains(&c)) {
        Object::String(s.as_bytes().to_vec(), StringFormat::Literal)
    } else {
        let mut bytes = vec![0xFE, 0xFF];
        for unit in s.encode_utf16() {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        Object::String(bytes, StringFormat::Hexadecimal)
    }
}

/// Decode a PDF text string (UTF-16BE with BOM, UTF-8 with BOM, or PDFDocEncoding≈Latin-1).
pub fn decode_text_string(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(&bytes[3..]).into_owned()
    } else {
        bytes.iter().map(|&b| b as char).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_literal_strings() {
        let mut b = Vec::new();
        serialize(
            &mut b,
            &Object::String(b"a(b)\\c".to_vec(), StringFormat::Literal),
        );
        assert_eq!(b, b"(a\\(b\\)\\\\c)");
    }

    #[test]
    fn reals_have_no_exponent() {
        let mut b = Vec::new();
        write_real(&mut b, 0.00001);
        assert_eq!(b, b"0");
        let mut b = Vec::new();
        write_real(&mut b, 12.5);
        assert_eq!(b, b"12.5");
    }

    #[test]
    fn runs_group_consecutive_ids() {
        let mut m = BTreeMap::new();
        m.insert((3, 0), 10);
        m.insert((4, 0), 20);
        m.insert((9, 0), 30);
        let r = runs(&m);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].0, 3);
        assert_eq!(r[0].1.len(), 2);
    }
}
