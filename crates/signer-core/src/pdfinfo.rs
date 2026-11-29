//! Read-only inspection helpers: signature state, page geometry and content
//! fingerprints used for modification detection.

use std::collections::{BTreeSet, HashSet};

use lopdf::{Dictionary, Document, Object, ObjectId};
use sha2::{Digest, Sha256};

use crate::incremental::{decode_text_string, serialize};

/// Signature-related state of a document.
#[derive(Debug, Clone, Default)]
pub struct SignatureState {
    /// Fully-qualified names of every form field.
    pub field_names: BTreeSet<String>,
    /// Number of signature fields that carry a value (are signed).
    pub signed_fields: usize,
    /// `/P` of the certification signature referenced by `/Perms /DocMDP`.
    pub docmdp_permission: Option<u8>,
}

/// Heuristic check for an `/Encrypt` entry when lopdf could not parse the file.
pub fn looks_encrypted(pdf: &[u8]) -> bool {
    let tail = &pdf[pdf.len().saturating_sub(64 * 1024)..];
    tail.windows(8).any(|w| w == b"/Encrypt")
}

pub fn signature_state(doc: &Document) -> SignatureState {
    let mut state = SignatureState::default();
    let Ok(catalog) = doc.catalog() else { return state };

    if let Some(af) = resolve_dict(doc, catalog.get(b"AcroForm").ok()) {
        if let Some(fields) = resolve_array(doc, af.get(b"Fields").ok()) {
            let mut seen = HashSet::new();
            for f in fields {
                walk_field(doc, f, "", &mut state, &mut seen, 0);
            }
        }
    }
    state.docmdp_permission = docmdp_permission(doc, catalog);
    state
}

fn walk_field(
    doc: &Document,
    obj: &Object,
    parent: &str,
    state: &mut SignatureState,
    seen: &mut HashSet<ObjectId>,
    depth: usize,
) {
    if depth > 32 {
        return;
    }
    if let Object::Reference(id) = obj {
        if !seen.insert(*id) {
            return;
        }
    }
    let Some(d) = resolve_dict(doc, Some(obj)) else { return };
    let partial = d
        .get(b"T")
        .ok()
        .and_then(|t| t.as_str().ok())
        .map(decode_text_string);
    let full = match (&partial, parent.is_empty()) {
        (Some(p), true) => p.clone(),
        (Some(p), false) => format!("{parent}.{p}"),
        (None, _) => parent.to_string(),
    };
    if partial.is_some() {
        state.field_names.insert(full.clone());
    }
    let is_sig = d.get(b"FT").ok().and_then(|n| n.as_name().ok()) == Some(b"Sig".as_slice());
    if is_sig && d.get(b"V").is_ok() {
        state.signed_fields += 1;
    }
    if let Some(kids) = resolve_array(doc, d.get(b"Kids").ok()) {
        for k in kids {
            walk_field(doc, k, &full, state, seen, depth + 1);
        }
    }
}

fn docmdp_permission(doc: &Document, catalog: &Dictionary) -> Option<u8> {
    let perms = resolve_dict(doc, catalog.get(b"Perms").ok())?;
    let sig = resolve_dict(doc, perms.get(b"DocMDP").ok())?;
    Some(docmdp_p_of_sig(doc, sig).unwrap_or(2))
}

/// `/P` value of a signature dictionary's DocMDP reference, if it has one.
pub fn docmdp_p_of_sig(doc: &Document, sig: &Dictionary) -> Option<u8> {
    let refs = resolve_array(doc, sig.get(b"Reference").ok())?;
    for r in refs {
        let Some(r) = resolve_dict(doc, Some(r)) else { continue };
        if r.get(b"TransformMethod").ok().and_then(|n| n.as_name().ok()) == Some(b"DocMDP".as_slice()) {
            let p = resolve_dict(doc, r.get(b"TransformParams").ok())
                .and_then(|tp| tp.get(b"P").ok())
                .and_then(|p| p.as_i64().ok())
                .unwrap_or(2);
            return Some(p.clamp(1, 3) as u8);
        }
    }
    None
}

pub(crate) fn resolve_dict<'a>(doc: &'a Document, obj: Option<&'a Object>) -> Option<&'a Dictionary> {
    match obj? {
        Object::Dictionary(d) => Some(d),
        Object::Reference(id) => doc.get_dictionary(*id).ok(),
        _ => None,
    }
}

pub(crate) fn resolve_array<'a>(doc: &'a Document, obj: Option<&'a Object>) -> Option<&'a Vec<Object>> {
    match obj? {
        Object::Array(a) => Some(a),
        Object::Reference(id) => doc.get_object(*id).ok()?.as_array().ok(),
        _ => None,
    }
}

/// Page boxes and rotation, with inheritance from the page tree resolved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageGeometry {
    /// `[llx, lly, urx, ury]`
    pub media_box: [f64; 4],
    pub crop_box: [f64; 4],
    /// Clockwise rotation in degrees (0, 90, 180, 270).
    pub rotate: i64,
}

impl PageGeometry {
    pub fn of(doc: &Document, page_id: ObjectId) -> Self {
        let media = inherited(doc, page_id, b"MediaBox")
            .and_then(|o| rect_of(doc, &o))
            .unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let crop = inherited(doc, page_id, b"CropBox")
            .and_then(|o| rect_of(doc, &o))
            .map(|c| intersect(c, media))
            .unwrap_or(media);
        let rotate = inherited(doc, page_id, b"Rotate")
            .and_then(|o| o.as_i64().ok())
            .unwrap_or(0)
            .rem_euclid(360);
        Self { media_box: media, crop_box: crop, rotate }
    }
}

fn inherited(doc: &Document, mut id: ObjectId, key: &[u8]) -> Option<Object> {
    for _ in 0..64 {
        let d = doc.get_dictionary(id).ok()?;
        if let Ok(v) = d.get(key) {
            return Some(v.clone());
        }
        id = d.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

fn rect_of(doc: &Document, o: &Object) -> Option<[f64; 4]> {
    let arr = match o {
        Object::Array(a) => a.clone(),
        Object::Reference(id) => doc.get_object(*id).ok()?.as_array().ok()?.clone(),
        _ => return None,
    };
    if arr.len() != 4 {
        return None;
    }
    let mut v = [0.0; 4];
    for (i, o) in arr.iter().enumerate() {
        v[i] = match o {
            Object::Integer(n) => *n as f64,
            Object::Real(f) => f64::from(*f),
            _ => return None,
        };
    }
    Some([v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])])
}

fn intersect(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let r = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    if r[0] < r[2] && r[1] < r[3] { r } else { b }
}

/// Hash of every page's visible content: the page dictionary (except
/// `/Annots`, `/Parent` and other volatile keys) and everything it references,
/// including content streams, fonts and images. Annotations and form fields
/// are excluded because DocMDP P=2 and approval signatures permit them.
pub fn content_fingerprint(doc: &Document) -> Vec<[u8; 32]> {
    doc.get_pages()
        .values()
        .map(|&page_id| {
            let mut h = Sha256::new();
            let mut seen = HashSet::new();
            if let Ok(page) = doc.get_dictionary(page_id) {
                let mut d = page.clone();
                for k in [b"Annots".as_slice(), b"Parent", b"StructParents", b"PieceInfo", b"LastModified", b"Metadata"] {
                    d.remove(k);
                }
                for k in [b"MediaBox".as_slice(), b"CropBox", b"Rotate", b"Resources"] {
                    if d.get(k).is_err() {
                        if let Some(v) = inherited(doc, page_id, k) {
                            d.set(k.to_vec(), v);
                        }
                    }
                }
                hash_object(doc, &Object::Dictionary(d), &mut h, &mut seen, 0);
            }
            h.finalize().into()
        })
        .collect()
}

fn hash_object(doc: &Document, obj: &Object, h: &mut Sha256, seen: &mut HashSet<ObjectId>, depth: usize) {
    if depth > 64 {
        return;
    }
    match obj {
        Object::Reference(id) => {
            if !seen.insert(*id) {
                h.update(format!("@{} {}", id.0, id.1));
                return;
            }
            match doc.get_object(*id) {
                Ok(o) => hash_object(doc, o, h, seen, depth + 1),
                Err(_) => h.update(b"missing"),
            }
        }
        Object::Array(a) => {
            h.update(b"[");
            for o in a {
                hash_object(doc, o, h, seen, depth + 1);
            }
            h.update(b"]");
        }
        Object::Dictionary(d) => {
            h.update(b"<<");
            for (k, v) in d.iter() {
                if k.as_slice() == b"Parent" {
                    continue;
                }
                h.update(k);
                hash_object(doc, v, h, seen, depth + 1);
            }
            h.update(b">>");
        }
        Object::Stream(s) => {
            hash_object(doc, &Object::Dictionary(s.dict.clone()), h, seen, depth + 1);
            match s.decompressed_content() {
                Ok(c) => h.update(&c),
                Err(_) => h.update(&s.content),
            }
        }
        other => {
            let mut buf = Vec::new();
            serialize(&mut buf, other);
            h.update(&buf);
        }
    }
}
