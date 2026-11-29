//! Shared fixtures: an in-memory sample PDF and freshly generated identities.
#![allow(dead_code)]

use lopdf::{dictionary, Document, Object, Stream};
use signer_core::{generate_self_signed_p12, KeyAlgorithm, KeygenOptions, SigningIdentity};

/// Text drawn on page 1. Tests flip a byte inside it.
pub const MARKER: &[u8] = b"Original contract text";

/// Build a two-page PDF with an uncompressed content stream.
/// `modern` writes it with an xref stream and object streams.
pub fn sample_pdf(modern: bool) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! { "F1" => font_id },
    });
    let mut kids = Vec::new();
    for i in 1..=2 {
        let text = format!(
            "BT /F1 18 Tf 72 720 Td ({}) Tj ET\nBT /F1 12 Tf 72 690 Td (Page {i} of 2) Tj ET\n",
            String::from_utf8_lossy(MARKER)
        );
        let content_id = doc.add_object(Stream::new(dictionary! {}, text.into_bytes()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
        });
        kids.push(Object::Reference(page_id));
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => 2,
            "Resources" => resources_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    let mut out = Vec::new();
    if modern {
        doc.save_modern(&mut out).unwrap();
    } else {
        doc.save_to(&mut out).unwrap();
    }
    out
}

pub fn identity(cn: &str, alg: KeyAlgorithm, password: &str) -> (Vec<u8>, SigningIdentity) {
    let p12 = generate_self_signed_p12(
        &KeygenOptions {
            common_name: cn.into(),
            organization: Some("Test Org".into()),
            country: Some("DE".into()),
            algorithm: alg,
            ..Default::default()
        },
        password,
    )
    .expect("keygen");
    let id = SigningIdentity::from_p12_bytes(&p12, password).expect("load p12");
    (p12, id)
}

/// Offset of the marker text inside the original (first-revision) bytes.
pub fn marker_offset(pdf: &[u8]) -> usize {
    pdf.windows(MARKER.len())
        .position(|w| w == MARKER)
        .expect("marker present in content stream")
}
