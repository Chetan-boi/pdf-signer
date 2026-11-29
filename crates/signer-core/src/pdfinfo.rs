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
    let Ok(catalog) = doc.catalog() else {
        return state;
    };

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
    let Some(d) = resolve_dict(doc, Some(obj)) else {
        return;
    };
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
        let Some(r) = resolve_dict(doc, Some(r)) else {
            continue;
        };
        if r.get(b"TransformMethod")
            .ok()
            .and_then(|n| n.as_name().ok())
            == Some(b"DocMDP".as_slice())
        {
            let p = resolve_dict(doc, r.get(b"TransformParams").ok())
                .and_then(|tp| tp.get(b"P").ok())
                .and_then(|p| p.as_i64().ok())
                .unwrap_or(2);
            return Some(p.clamp(1, 3) as u8);
        }
    }
    None
}

pub(crate) fn resolve_dict<'a>(
    doc: &'a Document,
    obj: Option<&'a Object>,
) -> Option<&'a Dictionary> {
    match obj? {
        Object::Dictionary(d) => Some(d),
        Object::Reference(id) => doc.get_dictionary(*id).ok(),
        _ => None,
    }
}

pub(crate) fn resolve_array<'a>(
    doc: &'a Document,
    obj: Option<&'a Object>,
) -> Option<&'a Vec<Object>> {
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
        Self {
            media_box: media,
            crop_box: crop,
            rotate,
        }
    }

    /// Size of the page as displayed (crop box, after `/Rotate`), in points.
    pub fn display_size(&self) -> (f64, f64) {
        let w = self.crop_box[2] - self.crop_box[0];
        let h = self.crop_box[3] - self.crop_box[1];
        if self.rotate % 180 == 90 {
            (h, w)
        } else {
            (w, h)
        }
    }

    /// Convert a point in display space (points from the top-left corner of the
    /// page as shown on screen, y growing downwards) to PDF user space
    /// (origin bottom-left, y growing upwards).
    pub fn display_to_user(&self, u: f64, v: f64) -> (f64, f64) {
        let [x0, y0, x1, y1] = self.crop_box;
        match self.rotate {
            90 => (x0 + v, y0 + u),
            180 => (x1 - u, y0 + v),
            270 => (x1 - v, y1 - u),
            _ => (x0 + u, y1 - v),
        }
    }

    /// Inverse of [`display_to_user`](Self::display_to_user).
    pub fn user_to_display(&self, x: f64, y: f64) -> (f64, f64) {
        let [x0, y0, x1, y1] = self.crop_box;
        match self.rotate {
            90 => (y - y0, x - x0),
            180 => (x1 - x, y - y0),
            270 => (y1 - y, x1 - x),
            _ => (x - x0, y1 - y),
        }
    }

    /// Convert a display-space rectangle (top-left `u,v`, size `w,h`) into a
    /// user-space rectangle `[llx, lly, urx, ury]`.
    pub fn display_rect_to_user(&self, u: f64, v: f64, w: f64, h: f64) -> [f64; 4] {
        let (ax, ay) = self.display_to_user(u, v);
        let (bx, by) = self.display_to_user(u + w, v + h);
        [ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)]
    }

    /// Convert a user-space rectangle into display space as `(u, v, w, h)`.
    pub fn user_rect_to_display(&self, r: [f64; 4]) -> (f64, f64, f64, f64) {
        let (au, av) = self.user_to_display(r[0], r[1]);
        let (bu, bv) = self.user_to_display(r[2], r[3]);
        (au.min(bu), av.min(bv), (au - bu).abs(), (av - bv).abs())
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
    Some([
        v[0].min(v[2]),
        v[1].min(v[3]),
        v[0].max(v[2]),
        v[1].max(v[3]),
    ])
}

fn intersect(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let r = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    if r[0] < r[2] && r[1] < r[3] {
        r
    } else {
        b
    }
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
                for k in [
                    b"Annots".as_slice(),
                    b"Parent",
                    b"StructParents",
                    b"PieceInfo",
                    b"LastModified",
                    b"Metadata",
                ] {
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

fn hash_object(
    doc: &Document,
    obj: &Object,
    h: &mut Sha256,
    seen: &mut HashSet<ObjectId>,
    depth: usize,
) {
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

#[cfg(test)]
mod tests {
    use super::PageGeometry;

    fn geom(rotate: i64) -> PageGeometry {
        PageGeometry {
            media_box: [0.0, 0.0, 612.0, 792.0],
            crop_box: [10.0, 20.0, 610.0, 790.0],
            rotate,
        }
    }

    #[test]
    fn unrotated_flips_y_and_offsets_by_crop_box() {
        let g = geom(0);
        assert_eq!(g.display_size(), (600.0, 770.0));
        assert_eq!(g.display_to_user(0.0, 0.0), (10.0, 790.0));
        assert_eq!(g.display_to_user(600.0, 770.0), (610.0, 20.0));
        assert_eq!(
            g.display_rect_to_user(100.0, 50.0, 200.0, 60.0),
            [110.0, 680.0, 310.0, 740.0]
        );
    }

    #[test]
    fn round_trips_for_every_rotation() {
        for r in [0, 90, 180, 270] {
            let g = geom(r);
            let (w, h) = g.display_size();
            for (u, v) in [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h), (123.0, 45.0)] {
                let (x, y) = g.display_to_user(u, v);
                assert!(
                    (10.0..=610.0).contains(&x) && (20.0..=790.0).contains(&y),
                    "rot {r}: ({u},{v}) -> ({x},{y})"
                );
                let (u2, v2) = g.user_to_display(x, y);
                assert!((u - u2).abs() < 1e-9 && (v - v2).abs() < 1e-9, "rot {r}");
            }
            let user = g.display_rect_to_user(30.0, 40.0, 100.0, 50.0);
            let (u, v, rw, rh) = g.user_rect_to_display(user);
            assert_eq!((u, v, rw, rh), (30.0, 40.0, 100.0, 50.0), "rot {r}");
        }
    }

    #[test]
    fn rotated_90_maps_top_left_to_bottom_left_origin() {
        // Displayed rotated 90 degrees clockwise: the top-left of the screen is the
        // user-space origin corner (x0, y0).
        let g = geom(90);
        assert_eq!(g.display_size(), (770.0, 600.0));
        assert_eq!(g.display_to_user(0.0, 0.0), (10.0, 20.0));
    }
}
