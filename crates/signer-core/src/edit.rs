//! Basic PDF editing: page operations and text boxes.
//!
//! Every edit rewrites the whole file, so it invalidates any signature the
//! document carries. Rather than leave broken signatures behind, an edit
//! removes the signature fields (and the certification) from the result and
//! reports how many it removed; the caller decides whether that is
//! acceptable before saving over a signed file.

use std::collections::BTreeSet;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::appearance::{write_win_ansi_string, Rgb};
use crate::error::{Result, SignerError};
use crate::incremental::write_real;
use crate::sign::load_document;

/// Text added to a page.
#[derive(Debug, Clone, PartialEq)]
pub struct TextBox {
    /// Zero-based page index.
    pub page: usize,
    /// Top-left corner of the first line, in PDF user space.
    pub x: f64,
    pub y: f64,
    /// Font size in points.
    pub size: f64,
    pub color: Rgb,
    /// The text; line breaks start new lines. Characters outside Latin-1
    /// are written as `?` (the text uses the standard Helvetica font).
    pub text: String,
}

/// One change to a document. Page numbers are zero-based.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// Turn a page by a quarter.
    RotatePage {
        page: usize,
        clockwise: bool,
    },
    DeletePage {
        page: usize,
    },
    /// Move page `from` so that it ends up at position `to`.
    MovePage {
        from: usize,
        to: usize,
    },
    /// Insert an empty page at position `at` (`0..=page count`), the size of
    /// its neighbour.
    InsertBlankPage {
        at: usize,
    },
    /// Insert every page of another PDF at position `at` (`0..=page count`).
    InsertPdf {
        at: usize,
        pdf: Vec<u8>,
    },
    AddText(TextBox),
}

/// The edited document.
#[derive(Debug, Clone)]
pub struct EditOutcome {
    pub pdf: Vec<u8>,
    /// Number of pages after the edit.
    pub pages: usize,
    /// Signatures that the edit removed (they would no longer verify).
    pub removed_signatures: usize,
}

fn failed(what: impl Into<String>) -> SignerError {
    SignerError::Edit(what.into())
}

fn out_of_range(page: usize, count: usize) -> SignerError {
    SignerError::PageOutOfRange {
        page: page as u32 + 1,
        count: count as u32,
    }
}

/// Apply `edit` to `pdf` and return the rewritten file.
pub fn edit_pdf(pdf: &[u8], edit: &Edit) -> Result<EditOutcome> {
    let mut doc = load_document(pdf)?;
    let mut pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let count = pages.len();
    let check = |page: usize| {
        if page < count {
            Ok(())
        } else {
            Err(out_of_range(page, count))
        }
    };
    match edit {
        Edit::RotatePage { page, clockwise } => {
            check(*page)?;
            let id = pages[*page];
            let current = inherited(&doc, id, b"Rotate")
                .and_then(|o| o.as_i64().ok())
                .unwrap_or(0);
            let turned = (current + if *clockwise { 90 } else { 270 }).rem_euclid(360);
            doc.get_dictionary_mut(id)?
                .set("Rotate", Object::Integer(turned));
        }
        Edit::DeletePage { page } => {
            check(*page)?;
            if count == 1 {
                return Err(failed("a document needs at least one page"));
            }
            pages.remove(*page);
        }
        Edit::MovePage { from, to } => {
            check(*from)?;
            check(*to)?;
            let id = pages.remove(*from);
            pages.insert(*to, id);
        }
        Edit::InsertBlankPage { at } => {
            if *at > count {
                return Err(out_of_range(*at, count));
            }
            // The size of the page it follows (or precedes, at the start).
            let neighbour = pages[at.saturating_sub(1).min(count - 1)];
            let mut page = Dictionary::new();
            page.set("Type", Object::Name(b"Page".to_vec()));
            for key in [b"MediaBox".as_slice(), b"CropBox", b"Rotate"] {
                if let Some(v) = inherited(&doc, neighbour, key) {
                    page.set(key, v);
                }
            }
            if !page.has(b"MediaBox") {
                page.set(
                    "MediaBox",
                    Object::Array([0, 0, 612, 792].map(Object::Integer).to_vec()),
                );
            }
            page.set("Resources", Object::Dictionary(Dictionary::new()));
            let id = doc.add_object(page);
            pages.insert(*at, id);
        }
        Edit::InsertPdf { at, pdf: other } => {
            if *at > count {
                return Err(out_of_range(*at, count));
            }
            let mut other = load_document(other)?;
            other.renumber_objects_with(doc.max_id + 1);
            let added: Vec<ObjectId> = other.get_pages().into_values().collect();
            if added.is_empty() {
                return Err(failed("the PDF to insert has no pages"));
            }
            doc.max_id = other.max_id;
            doc.objects.extend(other.objects);
            // Their signature fields are not carried over: remove the widgets.
            for &id in &added {
                materialise(&mut doc, id);
                if let Ok(d) = doc.get_dictionary_mut(id) {
                    d.remove(b"Annots");
                }
            }
            pages.splice(*at..*at, added);
        }
        Edit::AddText(text) => {
            check(text.page)?;
            add_text(&mut doc, pages[text.page], text)?;
        }
    }
    let removed_signatures = strip_signatures(&mut doc);
    set_pages(&mut doc, &pages)?;
    Ok(EditOutcome {
        pdf: save(doc)?,
        pages: pages.len(),
        removed_signatures,
    })
}

/// A new document with only the given pages of `pdf`, in the given order.
pub fn extract_pages(pdf: &[u8], pages: &[usize]) -> Result<Vec<u8>> {
    let mut doc = load_document(pdf)?;
    let all: Vec<ObjectId> = doc.get_pages().into_values().collect();
    if pages.is_empty() {
        return Err(failed("no pages chosen"));
    }
    let chosen = pages
        .iter()
        .map(|&p| all.get(p).copied().ok_or(out_of_range(p, all.len())))
        .collect::<Result<Vec<_>>>()?;
    strip_signatures(&mut doc);
    set_pages(&mut doc, &chosen)?;
    save(doc)
}

fn save(mut doc: Document) -> Result<Vec<u8>> {
    doc.prune_objects();
    let mut out = Vec::new();
    doc.save_to(&mut out)
        .map_err(|e| failed(format!("the edited PDF could not be written: {e}")))?;
    Ok(out)
}

/// Attributes a page may inherit from its ancestors in the page tree.
const INHERITED: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// The value of `key` for a page, looking up the page tree.
fn inherited(doc: &Document, page: ObjectId, key: &[u8]) -> Option<Object> {
    let mut id = page;
    for _ in 0..64 {
        let d = doc.get_dictionary(id).ok()?;
        if let Ok(v) = d.get(key) {
            return Some(v.clone());
        }
        id = d.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

/// Copy the inherited attributes into the page itself.
fn materialise(doc: &mut Document, page: ObjectId) {
    for key in INHERITED {
        let own = doc.get_dictionary(page).is_ok_and(|d| d.has(key));
        if own {
            continue;
        }
        if let Some(v) = inherited(doc, page, key) {
            if let Ok(d) = doc.get_dictionary_mut(page) {
                d.set(key, v);
            }
        }
    }
}

/// Rebuild the page tree as one flat node holding `pages` in order.
fn set_pages(doc: &mut Document, pages: &[ObjectId]) -> Result<()> {
    // While the old tree is still intact.
    for &p in pages {
        materialise(doc, p);
    }
    let root = doc
        .catalog()?
        .get(b"Pages")
        .and_then(Object::as_reference)
        .map_err(|_| failed("the document has no page tree"))?;
    for &p in pages {
        doc.get_dictionary_mut(p)?
            .set("Parent", Object::Reference(root));
    }
    let node = doc.get_dictionary_mut(root)?;
    node.set(
        "Kids",
        Object::Array(pages.iter().map(|&p| Object::Reference(p)).collect()),
    );
    node.set("Count", Object::Integer(pages.len() as i64));
    Ok(())
}

/// Remove signature fields, their widgets and the certification. Returns
/// the number of signed fields removed.
fn strip_signatures(doc: &mut Document) -> usize {
    let Ok(catalog_id) = doc.trailer.get(b"Root").and_then(Object::as_reference) else {
        return 0;
    };
    // Give an inline AcroForm its own object so it can be edited in place.
    let form_id = match doc
        .get_dictionary(catalog_id)
        .ok()
        .and_then(|c| c.get(b"AcroForm").ok().cloned())
    {
        Some(Object::Reference(id)) => id,
        Some(Object::Dictionary(d)) => {
            let id = doc.add_object(d);
            if let Ok(c) = doc.get_dictionary_mut(catalog_id) {
                c.set("AcroForm", Object::Reference(id));
            }
            id
        }
        _ => return 0,
    };
    let fields: Vec<ObjectId> = match doc
        .get_dictionary(form_id)
        .ok()
        .and_then(|f| f.get(b"Fields").ok())
    {
        Some(Object::Array(a)) => a.iter().filter_map(|o| o.as_reference().ok()).collect(),
        Some(Object::Reference(id)) => doc
            .get_object(*id)
            .ok()
            .and_then(|o| o.as_array().ok())
            .map(|a| a.iter().filter_map(|o| o.as_reference().ok()).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let mut gone = BTreeSet::new();
    let mut signed = 0;
    for id in fields {
        let Ok(field) = doc.get_dictionary(id) else {
            continue;
        };
        if !field
            .get(b"FT")
            .and_then(Object::as_name)
            .is_ok_and(|n| n == b"Sig")
        {
            continue;
        }
        if field.has(b"V") {
            signed += 1;
        }
        // The widget is usually the field itself; separate widgets are kids.
        if let Ok(kids) = field.get(b"Kids").and_then(Object::as_array) {
            gone.extend(kids.iter().filter_map(|o| o.as_reference().ok()));
        }
        gone.insert(id);
    }
    if gone.is_empty() {
        return 0;
    }
    remove_refs(doc, form_id, b"Fields", &gone);
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    for page in pages {
        remove_refs(doc, page, b"Annots", &gone);
    }
    if let Ok(form) = doc.get_dictionary_mut(form_id) {
        form.remove(b"SigFlags");
    }
    if let Ok(catalog) = doc.get_dictionary_mut(catalog_id) {
        catalog.remove(b"Perms");
    }
    signed
}

/// Remove references to `gone` from the array at `key` of `owner`; the
/// array may be inline or an object of its own.
fn remove_refs(doc: &mut Document, owner: ObjectId, key: &[u8], gone: &BTreeSet<ObjectId>) {
    let keep = |o: &Object| !matches!(o, Object::Reference(id) if gone.contains(id));
    let indirect = match doc.get_dictionary(owner).ok().and_then(|d| d.get(key).ok()) {
        Some(Object::Reference(id)) => Some(*id),
        Some(Object::Array(_)) => None,
        _ => return,
    };
    match indirect {
        Some(id) => {
            if let Ok(a) = doc.get_object_mut(id).and_then(Object::as_array_mut) {
                a.retain(keep);
            }
        }
        None => {
            if let Ok(a) = doc
                .get_dictionary_mut(owner)
                .and_then(|d| d.get_mut(key))
                .and_then(Object::as_array_mut)
            {
                a.retain(keep);
            }
        }
    }
}

/// A dictionary value that may be inline or a reference.
fn dict_value(doc: &Document, value: Option<&Object>) -> Dictionary {
    match value {
        Some(Object::Dictionary(d)) => d.clone(),
        Some(Object::Reference(id)) => doc.get_dictionary(*id).cloned().unwrap_or_default(),
        _ => Dictionary::new(),
    }
}

fn add_text(doc: &mut Document, page: ObjectId, t: &TextBox) -> Result<()> {
    if t.text.trim().is_empty() {
        return Err(failed("there is no text to add"));
    }
    if !(t.size.is_finite() && t.size > 0.0 && t.x.is_finite() && t.y.is_finite()) {
        return Err(failed("the text position or size is not valid"));
    }
    let size = t.size.clamp(2.0, 400.0);

    // The page gets its own copy of the resources (they may be shared with
    // other pages) with one more font.
    let mut font = Dictionary::new();
    font.set("Type", Object::Name(b"Font".to_vec()));
    font.set("Subtype", Object::Name(b"Type1".to_vec()));
    font.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
    font.set("Encoding", Object::Name(b"WinAnsiEncoding".to_vec()));
    let font_id = doc.add_object(font);
    let mut resources = dict_value(doc, inherited(doc, page, b"Resources").as_ref());
    let mut fonts = dict_value(doc, resources.get(b"Font").ok());
    let name = (0..)
        .map(|i| format!("PdfSignerHelv{i}"))
        .find(|n| !fonts.has(n.as_bytes()))
        .unwrap_or_default();
    fonts.set(name.as_bytes(), Object::Reference(font_id));
    resources.set("Font", Object::Dictionary(fonts));

    // Text upright as the reader sees the page, whatever its rotation.
    let rotate = inherited(doc, page, b"Rotate")
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(0)
        .rem_euclid(360);
    let (cos, sin) = match rotate {
        90 => (0.0, 1.0),
        180 => (-1.0, 0.0),
        270 => (0.0, -1.0),
        _ => (1.0, 0.0),
    };
    let mut c = Vec::new();
    let nums = |c: &mut Vec<u8>, values: &[f64]| {
        for v in values {
            write_real(c, *v);
            c.push(b' ');
        }
    };
    c.extend_from_slice(b"q\n");
    nums(&mut c, &t.color.map(|v| v.clamp(0.0, 1.0)));
    c.extend_from_slice(b"rg\n");
    nums(&mut c, &[cos, sin, -sin, cos, t.x, t.y]);
    c.extend_from_slice(b"cm\nBT\n");
    c.extend_from_slice(format!("/{name} ").as_bytes());
    nums(&mut c, &[size]);
    c.extend_from_slice(b"Tf\n");
    nums(&mut c, &[size * 1.25]);
    c.extend_from_slice(b"TL\n");
    // Helvetica's ascent: the first baseline sits this far below the top.
    nums(&mut c, &[0.0, -size * 0.76]);
    c.extend_from_slice(b"Td\n");
    for (i, line) in t.text.lines().enumerate() {
        if i > 0 {
            c.extend_from_slice(b"T*\n");
        }
        write_win_ansi_string(&mut c, line);
        c.extend_from_slice(b" Tj\n");
    }
    c.extend_from_slice(b"ET\nQ\n");

    // Existing content is wrapped in q/Q so that a graphics state it leaves
    // behind cannot move or restyle the new text.
    let existing: Vec<Object> = match doc.get_dictionary(page)?.get(b"Contents").ok() {
        Some(Object::Reference(id)) => match doc.get_object(*id) {
            Ok(Object::Array(a)) => a.clone(),
            Ok(_) => vec![Object::Reference(*id)],
            Err(_) => Vec::new(),
        },
        Some(Object::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    let stream = |doc: &mut Document, bytes: Vec<u8>| {
        Object::Reference(doc.add_object(Stream::new(Dictionary::new(), bytes)))
    };
    let mut contents = Vec::with_capacity(existing.len() + 2);
    if existing.is_empty() {
        contents.push(stream(doc, c));
    } else {
        contents.push(stream(doc, b"q\n".to_vec()));
        contents.extend(existing);
        let mut tail = b"Q\n".to_vec();
        tail.extend(c);
        contents.push(stream(doc, tail));
    }
    let d = doc.get_dictionary_mut(page)?;
    d.set("Resources", Object::Dictionary(resources));
    d.set("Contents", Object::Array(contents));
    Ok(())
}
