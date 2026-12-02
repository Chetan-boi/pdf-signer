//! PAdES signing: certification (DocMDP P=2) and approval signatures.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat};
use underskrift::cms::builder::PdfCmsBuilder;
use underskrift::CmsProfile;

use crate::appearance::{self, AppearanceOptions, AppearancePreset, AppearanceText, LogoImage};
use crate::error::{Result, SignerError};
use crate::identity::SigningIdentity;
use crate::incremental::{self, SigDictSpec, TrailerInfo};
use crate::pdfinfo::{self, PageGeometry};

/// Application name recorded in the signature's `/Prop_Build`.
pub const APP_NAME: &str = "PDF Signer";

/// Placement of a visible signature, in PDF user-space points (origin bottom-left).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SignatureRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Whether to certify the document when it carries no signature yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CertifyMode {
    /// Certify with DocMDP P=2 on the first signature, approval afterwards.
    #[default]
    Auto,
    /// Always add a plain approval signature.
    Never,
}

/// What to sign and how it should look.
#[derive(Debug, Clone, Default)]
pub struct SignRequest {
    /// Zero-based page index for the widget.
    pub page: u32,
    /// `None` creates an invisible signature.
    pub rect: Option<SignatureRect>,
    pub reason: Option<String>,
    pub location: Option<String>,
    pub contact_info: Option<String>,
    /// Display name shown in the box (when it differs from the certificate CN).
    pub name: Option<String>,
    /// E-mail address shown in the box.
    pub email: Option<String>,
    /// Phone number shown in the box.
    pub mobile: Option<String>,
    /// Visual design of the signature box.
    pub preset: AppearancePreset,
    /// Logo drawn by the logo presets.
    pub logo: Option<LogoImage>,
    /// Adjustable parts of the appearance (border, sizes, colours).
    pub appearance: AppearanceOptions,
    pub certify: CertifyMode,
    /// DocMDP permission when this signature certifies the document:
    /// 1 = no changes (locks the document), 2 = form filling and signing
    /// (default), 3 = also annotations. `0` means the default.
    pub docmdp_permission: u8,
    /// Show the date in the box in local time with its UTC offset instead of UTC.
    pub local_time: bool,
    /// Field name; defaults to the first free `SignatureN`.
    pub field_name: Option<String>,
    /// Signing time; defaults to now. Exposed for reproducible tests.
    pub signing_time: Option<DateTime<Utc>>,
}

/// Result of a successful signing operation.
#[derive(Debug, Clone)]
pub struct SignOutcome {
    /// The complete signed file: original bytes followed by the new revision.
    pub pdf: Vec<u8>,
    /// True if this signature certified the document (DocMDP).
    pub certified: bool,
    pub field_name: String,
    pub signing_time: DateTime<Utc>,
}

/// DocMDP permission level written on certification.
pub const DOCMDP_PERMISSION: i64 = 2;

/// Load a PDF for modification, rejecting encrypted files.
pub(crate) fn load_document(pdf: &[u8]) -> Result<Document> {
    match Document::load_mem(pdf) {
        Ok(doc) => {
            if doc.was_encrypted() || doc.trailer.get(b"Encrypt").is_ok() {
                Err(SignerError::EncryptedPdf)
            } else {
                Ok(doc)
            }
        }
        Err(e) => {
            if pdfinfo::looks_encrypted(pdf) {
                Err(SignerError::EncryptedPdf)
            } else {
                Err(SignerError::InvalidPdf(e.to_string()))
            }
        }
    }
}

/// Sign `pdf` and return the new file. The input bytes are preserved verbatim
/// as a prefix of the output.
pub fn sign_pdf(pdf: &[u8], identity: &SigningIdentity, req: &SignRequest) -> Result<SignOutcome> {
    let doc = load_document(pdf)?;
    let state = pdfinfo::signature_state(&doc);
    if state.docmdp_permission == Some(1) {
        return Err(SignerError::DocumentLocked);
    }
    let certify = req.certify == CertifyMode::Auto
        && state.signed_fields == 0
        && state.docmdp_permission.is_none();

    // ---- Page and rectangle ------------------------------------------------
    let pages = doc.get_pages();
    let page_count = pages.len() as u32;
    let page_id = *pages
        .get(&(req.page + 1))
        .ok_or(SignerError::PageOutOfRange {
            page: req.page + 1,
            count: page_count,
        })?;
    let geom = PageGeometry::of(&doc, page_id);
    let rect = match req.rect {
        Some(r) => Some(validate_rect(r, &geom)?),
        None => None,
    };

    // ---- Object allocation -------------------------------------------------
    let trailer_size = doc
        .trailer
        .get(b"Size")
        .and_then(Object::as_i64)
        .unwrap_or(0)
        .max(0) as u32;
    let mut next_id = trailer_size.max(doc.max_id + 1);
    let mut alloc = || {
        let id = (next_id, 0u16);
        next_id += 1;
        id
    };
    let sig_id = alloc();
    let field_id = alloc();
    let ap_id = alloc();
    let mut objects: BTreeMap<ObjectId, Object> = BTreeMap::new();

    let signing_time = req.signing_time.unwrap_or_else(Utc::now);
    // ISO-8601 with milliseconds for the visible box; /M carries whole seconds.
    let date_iso = if req.local_time {
        signing_time
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%dT%H:%M:%S%.3f%:z")
            .to_string()
    } else {
        signing_time.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
    };
    let permission = match req.docmdp_permission {
        0 => DOCMDP_PERMISSION,
        p @ 1..=3 => i64::from(p),
        p => {
            return Err(SignerError::Signing(format!(
                "invalid DocMDP permission {p} (use 1, 2 or 3)"
            )))
        }
    };
    if rect.is_some() && req.preset.needs_logo() && req.logo.is_none() {
        return Err(SignerError::Signing(format!(
            "the \"{}\" style needs a logo image",
            req.preset.label()
        )));
    }
    let field_name = req
        .field_name
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| unique_field_name(&state.field_names));
    if state.field_names.contains(&field_name) {
        return Err(SignerError::Signing(format!(
            "a field named '{field_name}' already exists"
        )));
    }

    // ---- Appearance --------------------------------------------------------
    let (abs_rect, ap_stream) = match rect {
        Some(r) => {
            let text = AppearanceText {
                signer_cn: identity.common_name.clone(),
                date_iso: date_iso.clone(),
                name: req.name.clone(),
                email: req.email.clone(),
                mobile: req.mobile.clone(),
                reason: req.reason.clone(),
                location: req.location.clone(),
            };
            // On rotated pages the appearance is drawn in the reader's orientation
            // and rotated back into user space through the form /Matrix.
            let rot = geom.rotate;
            let (bw, bh) = if rot % 180 == 90 {
                (r.height, r.width)
            } else {
                (r.width, r.height)
            };
            let logo = req.logo.as_ref().filter(|_| req.preset.needs_logo());
            let shapes = appearance::compose(
                bw,
                bh,
                &text,
                req.preset,
                logo.map(LogoImage::aspect),
                &req.appearance,
            );
            let content = appearance::content_stream_for(&shapes);
            let f1 = alloc();
            let f2 = alloc();
            objects.insert(f1, Object::Dictionary(standard_font("Helvetica")));
            objects.insert(f2, Object::Dictionary(standard_font("Helvetica-Bold")));
            let mut fonts = Dictionary::new();
            fonts.set(appearance::FONT_REGULAR, Object::Reference(f1));
            fonts.set(appearance::FONT_BOLD, Object::Reference(f2));
            let mut res = Dictionary::new();
            res.set("Font", Object::Dictionary(fonts));
            let mut procset = vec![
                Object::Name(b"PDF".to_vec()),
                Object::Name(b"Text".to_vec()),
            ];
            if let Some(logo) = logo.filter(|_| appearance::uses_image(&shapes)) {
                let (img, smask) = image_xobject(logo);
                let img_id = alloc();
                let mut img = img;
                if let Some(mask) = smask {
                    let mask_id = alloc();
                    objects.insert(mask_id, Object::Stream(mask));
                    img.dict.set("SMask", Object::Reference(mask_id));
                }
                objects.insert(img_id, Object::Stream(img));
                let mut xobjects = Dictionary::new();
                xobjects.set(appearance::IMAGE, Object::Reference(img_id));
                res.set("XObject", Object::Dictionary(xobjects));
                procset.push(Object::Name(b"ImageC".to_vec()));
                let mut states = Dictionary::new();
                for o in appearance::opacities(&shapes) {
                    let mut gs = Dictionary::new();
                    gs.set("Type", Object::Name(b"ExtGState".to_vec()));
                    gs.set("ca", Object::Real(o as f32));
                    gs.set("CA", Object::Real(o as f32));
                    states.set(appearance::gs_name(o), Object::Dictionary(gs));
                }
                if !states.is_empty() {
                    res.set("ExtGState", Object::Dictionary(states));
                }
            }
            res.set("ProcSet", Object::Array(procset));
            let mut xobj = form_xobject(bw, bh, Some(res), content);
            if let Some(m) = rotation_matrix(rot) {
                xobj.dict.set(
                    "Matrix",
                    Object::Array(m.iter().map(|&v| Object::Integer(v)).collect()),
                );
            }
            ([r.x, r.y, r.x + r.width, r.y + r.height], xobj)
        }
        None => ([0.0; 4], form_xobject(0.0, 0.0, None, Vec::new())),
    };
    objects.insert(ap_id, Object::Stream(ap_stream));

    // ---- Signature field / widget -------------------------------------------
    let mut field = Dictionary::new();
    field.set("Type", Object::Name(b"Annot".to_vec()));
    field.set("Subtype", Object::Name(b"Widget".to_vec()));
    field.set("FT", Object::Name(b"Sig".to_vec()));
    field.set("T", incremental::text_string(&field_name));
    field.set("V", Object::Reference(sig_id));
    field.set("F", Object::Integer(4 | 128)); // Print | Locked
    field.set("P", Object::Reference(page_id));
    field.set(
        "Rect",
        Object::Array(abs_rect.iter().map(|&v| Object::Real(v as f32)).collect()),
    );
    let mut ap = Dictionary::new();
    ap.set("N", Object::Reference(ap_id));
    field.set("AP", Object::Dictionary(ap));
    objects.insert(field_id, Object::Dictionary(field));

    // ---- Page /Annots --------------------------------------------------------
    let page_dict = doc.get_dictionary(page_id)?.clone();
    match page_dict.get(b"Annots") {
        Ok(Object::Reference(arr_id))
            if doc.get_object(*arr_id).and_then(Object::as_array).is_ok() =>
        {
            // Indirect array: append a new revision of the array, leave the page alone.
            let mut arr = doc.get_object(*arr_id)?.as_array()?.clone();
            arr.push(Object::Reference(field_id));
            objects.insert(*arr_id, Object::Array(arr));
        }
        Ok(Object::Array(arr)) => {
            let mut arr = arr.clone();
            arr.push(Object::Reference(field_id));
            let mut p = page_dict.clone();
            p.set("Annots", Object::Array(arr));
            objects.insert(page_id, Object::Dictionary(p));
        }
        _ => {
            let mut p = page_dict.clone();
            p.set("Annots", Object::Array(vec![Object::Reference(field_id)]));
            objects.insert(page_id, Object::Dictionary(p));
        }
    }

    // ---- AcroForm and catalog ----------------------------------------------
    let root_id = doc
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .map_err(|_| SignerError::InvalidPdf("trailer has no /Root".into()))?;
    let mut catalog = doc.get_dictionary(root_id)?.clone();
    let mut catalog_changed = false;

    let add_field = |af: &mut Dictionary, doc: &Document| -> Result<()> {
        let mut fields = match af.get(b"Fields") {
            Ok(Object::Array(a)) => a.clone(),
            Ok(Object::Reference(r)) => doc
                .get_object(*r)
                .and_then(Object::as_array)
                .cloned()
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        fields.push(Object::Reference(field_id));
        af.set("Fields", Object::Array(fields));
        af.set("SigFlags", Object::Integer(3)); // SignaturesExist | AppendOnly
        Ok(())
    };

    match catalog.get(b"AcroForm").ok().cloned() {
        Some(Object::Reference(af_id)) if doc.get_dictionary(af_id).is_ok() => {
            // A new revision of the indirect AcroForm; the original stays intact.
            let mut af = doc.get_dictionary(af_id)?.clone();
            add_field(&mut af, &doc)?;
            objects.insert(af_id, Object::Dictionary(af));
        }
        Some(Object::Dictionary(inline)) => {
            let mut af = inline;
            add_field(&mut af, &doc)?;
            catalog.set("AcroForm", Object::Dictionary(af));
            catalog_changed = true;
        }
        _ => {
            let af_id = alloc();
            let mut af = Dictionary::new();
            add_field(&mut af, &doc)?;
            objects.insert(af_id, Object::Dictionary(af));
            catalog.set("AcroForm", Object::Reference(af_id));
            catalog_changed = true;
        }
    }

    if certify {
        let mut perms = match catalog.get(b"Perms") {
            Ok(Object::Dictionary(d)) => d.clone(),
            _ => Dictionary::new(),
        };
        perms.set("DocMDP", Object::Reference(sig_id));
        catalog.set("Perms", Object::Dictionary(perms));
        catalog_changed = true;
    }
    if catalog_changed {
        objects.insert(root_id, Object::Dictionary(catalog));
    }

    // ---- Signature dictionary ------------------------------------------------
    let mut sig = Dictionary::new();
    sig.set("Type", Object::Name(b"Sig".to_vec()));
    sig.set("Filter", Object::Name(b"Adobe.PPKLite".to_vec()));
    sig.set("SubFilter", Object::Name(b"ETSI.CAdES.detached".to_vec()));
    sig.set(
        "M",
        Object::String(pdf_date(&signing_time).into_bytes(), StringFormat::Literal),
    );
    sig.set("Name", incremental::text_string(&identity.common_name));
    if let Some(r) = req.reason.as_deref().filter(|s| !s.trim().is_empty()) {
        sig.set("Reason", incremental::text_string(r.trim()));
    }
    if let Some(l) = req.location.as_deref().filter(|s| !s.trim().is_empty()) {
        sig.set("Location", incremental::text_string(l.trim()));
    }
    let contact = req
        .contact_info
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            let parts: Vec<&str> = [&req.email, &req.mobile]
                .into_iter()
                .filter_map(|v| v.as_deref().map(str::trim).filter(|s| !s.is_empty()))
                .collect();
            (!parts.is_empty()).then(|| parts.join(", "))
        });
    if let Some(c) = contact.as_deref() {
        sig.set("ContactInfo", incremental::text_string(c.trim()));
    }
    if certify {
        let mut tp = Dictionary::new();
        tp.set("Type", Object::Name(b"TransformParams".to_vec()));
        tp.set("P", Object::Integer(permission));
        tp.set("V", Object::Name(b"1.2".to_vec()));
        let mut sigref = Dictionary::new();
        sigref.set("Type", Object::Name(b"SigRef".to_vec()));
        sigref.set("TransformMethod", Object::Name(b"DocMDP".to_vec()));
        sigref.set("TransformParams", Object::Dictionary(tp));
        sig.set("Reference", Object::Array(vec![Object::Dictionary(sigref)]));
    }
    let mut app = Dictionary::new();
    app.set("Name", Object::Name(APP_NAME.replace(' ', "").into_bytes()));
    app.set(
        "REx",
        Object::String(
            env!("CARGO_PKG_VERSION").as_bytes().to_vec(),
            StringFormat::Literal,
        ),
    );
    let mut filter = Dictionary::new();
    filter.set("Name", Object::Name(b"Adobe.PPKLite".to_vec()));
    let mut prop = Dictionary::new();
    prop.set("Filter", Object::Dictionary(filter));
    prop.set("App", Object::Dictionary(app));
    sig.set("Prop_Build", Object::Dictionary(prop));

    // ---- Size the /Contents placeholder -------------------------------------
    let signer = identity.signer.as_ref();
    let builder = PdfCmsBuilder::new(signer).profile(CmsProfile::Pades);
    let dummy = vec![0u8; signer.digest_algorithm().digest(b"").len()];
    let probe = builder
        .build(&dummy)
        .map_err(|e| SignerError::Signing(format!("CMS construction: {e}")))?;
    let contents_len = probe.len() + 2048;

    // ---- Write, hash, sign, embed --------------------------------------------
    let trailer = TrailerInfo {
        size: next_id,
        root: root_id,
        info: doc.trailer.get(b"Info").ok().cloned(),
        id: doc.trailer.get(b"ID").ok().cloned(),
    };
    let spec = SigDictSpec {
        id: sig_id,
        entries: sig,
        contents_len,
    };
    let (mut out, ph) = incremental::write_update(pdf, &objects, &spec, &trailer)?;
    let br = ph.byte_range(out.len());
    incremental::patch_byte_range(&mut out, &ph, br)?;

    let mut hasher = signer.digest_algorithm().new_hasher();
    hasher.update(&out[br[0]..br[0] + br[1]]);
    hasher.update(&out[br[2]..br[2] + br[3]]);
    let hash = hasher.finalize();
    let cms = builder
        .build(&hash)
        .map_err(|e| SignerError::Signing(format!("CMS construction: {e}")))?;
    if cms.len() > contents_len {
        return Err(SignerError::Signing(
            "signature larger than reserved space".into(),
        ));
    }
    let hex = hex::encode_upper(&cms);
    out[ph.contents_start + 1..ph.contents_start + 1 + hex.len()].copy_from_slice(hex.as_bytes());

    debug_assert!(out.starts_with(pdf));
    Ok(SignOutcome {
        pdf: out,
        certified: certify,
        field_name,
        signing_time,
    })
}

fn validate_rect(r: SignatureRect, geom: &PageGeometry) -> Result<SignatureRect> {
    if !(r.x.is_finite() && r.y.is_finite() && r.width.is_finite() && r.height.is_finite()) {
        return Err(SignerError::InvalidRect(
            "coordinates must be finite numbers".into(),
        ));
    }
    if r.width < 10.0 || r.height < 6.0 {
        return Err(SignerError::InvalidRect(format!(
            "{:.1} x {:.1} pt is too small (minimum 10 x 6 pt)",
            r.width, r.height
        )));
    }
    let [llx, lly, urx, ury] = geom.media_box;
    if r.x + r.width <= llx || r.x >= urx || r.y + r.height <= lly || r.y >= ury {
        return Err(SignerError::InvalidRect(format!(
            "the box lies outside the page (page area is {llx:.0},{lly:.0} to {urx:.0},{ury:.0})"
        )));
    }
    Ok(r)
}

fn unique_field_name(existing: &BTreeSet<String>) -> String {
    (1..)
        .map(|i| format!("Signature{i}"))
        .find(|n| !existing.contains(n))
        .expect("an unused name always exists")
}

/// Form matrix that counter-rotates an upright appearance for a page shown
/// rotated clockwise by `rotate` degrees.
fn rotation_matrix(rotate: i64) -> Option<[i64; 6]> {
    match rotate {
        90 => Some([0, 1, -1, 0, 0, 0]),
        180 => Some([-1, 0, 0, -1, 0, 0]),
        270 => Some([0, -1, 1, 0, 0, 0]),
        _ => None,
    }
}

/// Build the image XObject (and soft mask) for a logo.
fn image_xobject(logo: &LogoImage) -> (Stream, Option<Stream>) {
    let image_dict = |cs: &str| {
        let mut d = Dictionary::new();
        d.set("Type", Object::Name(b"XObject".to_vec()));
        d.set("Subtype", Object::Name(b"Image".to_vec()));
        d.set("Width", Object::Integer(i64::from(logo.width)));
        d.set("Height", Object::Integer(i64::from(logo.height)));
        d.set("ColorSpace", Object::Name(cs.as_bytes().to_vec()));
        d.set("BitsPerComponent", Object::Integer(8));
        d.set("Interpolate", Object::Boolean(true));
        d
    };
    let mut img = Stream::new(image_dict("DeviceRGB"), logo.rgb.clone());
    let _ = img.compress();
    let mask = logo.alpha.as_ref().map(|a| {
        let mut m = Stream::new(image_dict("DeviceGray"), a.clone());
        let _ = m.compress();
        m
    });
    (img, mask)
}

fn standard_font(base: &str) -> Dictionary {
    let mut d = Dictionary::new();
    d.set("Type", Object::Name(b"Font".to_vec()));
    d.set("Subtype", Object::Name(b"Type1".to_vec()));
    d.set("BaseFont", Object::Name(base.as_bytes().to_vec()));
    d.set("Encoding", Object::Name(b"WinAnsiEncoding".to_vec()));
    d
}

fn form_xobject(w: f64, h: f64, resources: Option<Dictionary>, content: Vec<u8>) -> Stream {
    let mut d = Dictionary::new();
    d.set("Type", Object::Name(b"XObject".to_vec()));
    d.set("Subtype", Object::Name(b"Form".to_vec()));
    d.set("FormType", Object::Integer(1));
    d.set(
        "BBox",
        Object::Array(vec![
            0.into(),
            0.into(),
            Object::Real(w as f32),
            Object::Real(h as f32),
        ]),
    );
    d.set(
        "Resources",
        Object::Dictionary(resources.unwrap_or_default()),
    );
    Stream::new(d, content)
}

/// PDF date string `D:YYYYMMDDHHmmSS+00'00'`.
fn pdf_date(t: &DateTime<Utc>) -> String {
    t.format("D:%Y%m%d%H%M%S+00'00'").to_string()
}
