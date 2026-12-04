//! End-to-end signing and verification tests.

mod common;

use common::*;
use signer_core::*;

fn visible(page: u32, reason: &str) -> SignRequest {
    SignRequest {
        page,
        rect: Some(SignatureRect {
            x: 72.0,
            y: 80.0,
            width: 240.0,
            height: 70.0,
        }),
        reason: Some(reason.into()),
        location: Some("Berlin, Germany".into()),
        ..Default::default()
    }
}

/// Requirement 1: a single certification signature with DocMDP P=2 verifies.
#[test]
fn single_certification_signature_verifies() {
    let pdf = sample_pdf(false);
    let (_, alice) = identity("Alice Example", KeyAlgorithm::Rsa2048, "alice-pw");

    let out = sign_pdf(&pdf, &alice, &visible(0, "Author approval")).unwrap();
    assert!(out.certified, "first signature must certify");
    assert!(
        out.pdf.starts_with(&pdf),
        "original bytes must be preserved as a prefix"
    );

    let report = verify_pdf(&out.pdf).unwrap();
    assert_eq!(report.signatures.len(), 1);
    assert_eq!(report.docmdp_permission, Some(2));
    let s = &report.signatures[0];
    assert_eq!(s.status, SignatureStatus::Valid, "notes: {:?}", s.notes);
    assert_eq!(s.certification, Some(2));
    assert_eq!(s.signer_cn, "Alice Example");
    assert!(s.crypto_ok && s.covers_whole_document && s.self_signed);
    assert_eq!(s.reason.as_deref(), Some("Author approval"));
    assert_eq!(s.location.as_deref(), Some("Berlin, Germany"));
    assert_eq!(s.page, Some(0));
    assert!(report.all_valid());

    // The DocMDP structures are where Acrobat expects them.
    let text = String::from_utf8_lossy(&out.pdf);
    assert!(text.contains("/TransformMethod /DocMDP"));
    assert!(text.contains("/P 2"));
    assert!(text.contains("/Perms <</DocMDP"));
    assert!(text.contains("/SubFilter /ETSI.CAdES.detached"));
}

/// Requirement 2: a counter-signature with a second certificate verifies for both signers.
#[test]
fn countersignature_verifies_for_both_signers() {
    let pdf = sample_pdf(false);
    let (_, alice) = identity("Alice Example", KeyAlgorithm::Rsa2048, "alice-pw");
    let (_, bob) = identity("Bob Reviewer", KeyAlgorithm::EcdsaP256, "bob-pw");

    let first = sign_pdf(&pdf, &alice, &visible(0, "Author")).unwrap();
    let second = sign_pdf(&first.pdf, &bob, &visible(1, "Reviewer")).unwrap();
    assert!(first.certified);
    assert!(
        !second.certified,
        "second signature must be an approval signature"
    );
    assert!(
        second.pdf.starts_with(&first.pdf),
        "first revision must be untouched"
    );
    assert_ne!(first.field_name, second.field_name);

    let report = verify_pdf(&second.pdf).unwrap();
    assert_eq!(report.signatures.len(), 2);
    let (a, b) = (&report.signatures[0], &report.signatures[1]);
    assert_eq!(a.signer_cn, "Alice Example");
    assert_eq!(b.signer_cn, "Bob Reviewer");
    assert_eq!(a.status, SignatureStatus::Valid, "alice: {:?}", a.notes);
    assert_eq!(b.status, SignatureStatus::Valid, "bob: {:?}", b.notes);
    assert_eq!(a.certification, Some(2));
    assert_eq!(b.certification, None);
    assert!(!a.covers_whole_document && b.covers_whole_document);
    assert_eq!(b.page, Some(1));
    assert!(report.all_valid());

    // The second revision appends a new AcroForm revision instead of editing the first.
    let tail = String::from_utf8_lossy(&second.pdf[first.pdf.len()..]).into_owned();
    assert!(
        !tail.contains("/DocMDP"),
        "approval revision must not rewrite DocMDP data"
    );
}

/// Requirement 3: flipping one byte of the original content stream breaks both signatures.
#[test]
fn flipping_a_content_byte_fails_both_signatures() {
    let pdf = sample_pdf(false);
    let (_, alice) = identity("Alice Example", KeyAlgorithm::Rsa2048, "alice-pw");
    let (_, bob) = identity("Bob Reviewer", KeyAlgorithm::EcdsaP256, "bob-pw");
    let first = sign_pdf(&pdf, &alice, &visible(0, "Author")).unwrap();
    let mut signed = sign_pdf(&first.pdf, &bob, &visible(1, "Reviewer"))
        .unwrap()
        .pdf;

    let off = marker_offset(&pdf);
    assert!(off < pdf.len(), "marker is in the original revision");
    signed[off] ^= 0x01; // 'O' -> 'N'

    let report = verify_pdf(&signed).unwrap();
    assert_eq!(report.signatures.len(), 2);
    for s in &report.signatures {
        assert_eq!(
            s.status,
            SignatureStatus::Tampered,
            "{} should be tampered: {:?}",
            s.signer_cn,
            s.notes
        );
        assert!(!s.crypto_ok);
    }
    assert!(!report.all_valid());
}

#[test]
fn works_with_xref_stream_documents() {
    let pdf = sample_pdf(true);
    let (_, alice) = identity("Alice Example", KeyAlgorithm::EcdsaP256, "pw");
    let (_, bob) = identity("Bob Reviewer", KeyAlgorithm::EcdsaP256, "pw");
    let first = sign_pdf(&pdf, &alice, &visible(0, "One")).unwrap();
    let second = sign_pdf(&first.pdf, &bob, &visible(0, "Two")).unwrap();
    let tail = &second.pdf[first.pdf.len()..];
    assert!(
        String::from_utf8_lossy(tail).contains("/Type /XRef"),
        "xref stream style is kept"
    );
    let report = verify_pdf(&second.pdf).unwrap();
    assert!(
        report.all_valid(),
        "{:#?}",
        report
            .signatures
            .iter()
            .map(|s| &s.notes)
            .collect::<Vec<_>>()
    );
}

#[test]
fn invisible_signature_verifies() {
    let pdf = sample_pdf(false);
    let (_, alice) = identity("Alice Example", KeyAlgorithm::EcdsaP256, "pw");
    let out = sign_pdf(&pdf, &alice, &SignRequest::default()).unwrap();
    let report = verify_pdf(&out.pdf).unwrap();
    assert!(report.all_valid());
    assert_eq!(report.signatures[0].rect, None);
}

#[test]
fn appended_content_change_after_signing_is_tampering() {
    // An attacker appends an unsigned incremental update that replaces the page content.
    let pdf = sample_pdf(false);
    let (_, alice) = identity("Alice Example", KeyAlgorithm::EcdsaP256, "pw");
    let signed = sign_pdf(&pdf, &alice, &visible(0, "Author")).unwrap().pdf;

    let doc = lopdf::Document::load_mem(&signed).unwrap();
    let page_id = *doc.get_pages().get(&1).unwrap();
    let content_id = doc.get_page_contents(page_id)[0];
    let mut objects = std::collections::BTreeMap::new();
    objects.insert(
        content_id,
        lopdf::Object::Stream(lopdf::Stream::new(
            lopdf::Dictionary::new(),
            b"BT /F1 18 Tf 72 720 Td (Forged text) Tj ET".to_vec(),
        )),
    );
    let mut forged = signed.clone();
    forged.extend(append_unsigned_update(&signed, &doc, &objects));

    let report = verify_pdf(&forged).unwrap();
    let s = &report.signatures[0];
    assert!(s.crypto_ok, "the original signed bytes are still intact");
    assert_eq!(s.status, SignatureStatus::Tampered, "{:?}", s.notes);
    assert!(s.content_modified_after);
    assert!(report.unsigned_changes_after_last_signature);
}

#[test]
fn wrong_password_is_reported() {
    let (p12, _) = identity("Carol", KeyAlgorithm::EcdsaP256, "right");
    let err = SigningIdentity::from_p12_bytes(&p12, "wrong").unwrap_err();
    assert!(matches!(err, SignerError::BadPassword), "{err:?}");
    let err = SigningIdentity::from_p12_bytes(b"not a p12", "x").unwrap_err();
    assert!(matches!(err, SignerError::InvalidCertificate(_)), "{err:?}");
}

#[test]
fn rejects_bad_page_and_rect() {
    let pdf = sample_pdf(false);
    let (_, alice) = identity("Alice", KeyAlgorithm::EcdsaP256, "pw");
    let err = sign_pdf(&pdf, &alice, &visible(5, "x")).unwrap_err();
    assert!(
        matches!(err, SignerError::PageOutOfRange { page: 6, count: 2 }),
        "{err:?}"
    );
    let mut req = visible(0, "x");
    req.rect = Some(SignatureRect {
        x: 2000.0,
        y: 2000.0,
        width: 100.0,
        height: 40.0,
    });
    assert!(matches!(
        sign_pdf(&pdf, &alice, &req).unwrap_err(),
        SignerError::InvalidRect(_)
    ));
}

#[test]
fn unsigned_pdf_has_no_signatures() {
    let report = verify_pdf(&sample_pdf(false)).unwrap();
    assert!(report.signatures.is_empty());
    assert!(!report.all_valid());
}

#[test]
fn garbage_is_not_a_pdf() {
    assert!(matches!(
        inspect_pdf(b"hello").unwrap_err(),
        SignerError::InvalidPdf(_)
    ));
}

/// Minimal classic-xref incremental update, used to simulate an attacker.
fn append_unsigned_update(
    original: &[u8],
    doc: &lopdf::Document,
    objects: &std::collections::BTreeMap<lopdf::ObjectId, lopdf::Object>,
) -> Vec<u8> {
    use std::io::Write;
    let prev = signer_core::incremental::last_startxref(original).unwrap();
    let mut out = Vec::new();
    let mut entries = Vec::new();
    for (id, obj) in objects {
        entries.push((*id, original.len() + out.len()));
        writeln!(out, "{} {} obj", id.0, id.1).unwrap();
        signer_core::incremental::serialize(&mut out, obj);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = original.len() + out.len();
    out.extend_from_slice(b"xref\n");
    for (id, off) in &entries {
        write!(out, "{} 1\n{:010} {:05} n\r\n", id.0, off, id.1).unwrap();
    }
    let size = doc.trailer.get(b"Size").unwrap().as_i64().unwrap();
    let root = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
    write!(
        out,
        "trailer\n<</Size {size}/Root {} {} R/Prev {prev}>>\nstartxref\n{xref}\n%%EOF\n",
        root.0, root.1
    )
    .unwrap();
    out
}

fn test_logo() -> LogoImage {
    // 40x20 red rectangle with a transparent border.
    let (w, h) = (40u32, 20u32);
    let mut rgb = Vec::new();
    let mut alpha = Vec::new();
    for y in 0..h {
        for x in 0..w {
            rgb.extend_from_slice(&[220, 30, 40]);
            alpha.push(if x < 2 || y < 2 || x >= w - 2 || y >= h - 2 {
                0
            } else {
                255
            });
        }
    }
    LogoImage {
        width: w,
        height: h,
        rgb,
        alpha: Some(alpha),
    }
}

#[test]
fn every_preset_signs_and_verifies() {
    let pdf = sample_pdf(false);
    let (_, alice) = identity("Alice Example", KeyAlgorithm::EcdsaP256, "pw");
    let mut current = pdf.clone();
    for (i, preset) in AppearancePreset::ALL.into_iter().enumerate() {
        let req = SignRequest {
            page: 0,
            rect: Some(SignatureRect {
                x: 40.0,
                y: 40.0 + 80.0 * i as f64,
                width: 260.0,
                height: 70.0,
            }),
            reason: Some("Approved".into()),
            name: Some("Alice E.".into()),
            email: Some("alice@example.com".into()),
            mobile: Some("+49 30 1234567".into()),
            preset,
            logo: preset.needs_logo().then(test_logo),
            ..Default::default()
        };
        let out = sign_pdf(&current, &alice, &req).unwrap();
        let tail = String::from_utf8_lossy(&out.pdf[current.len()..]).into_owned();
        assert_eq!(
            tail.contains("/Subtype /Image"),
            preset.needs_logo(),
            "{preset:?}"
        );
        if preset == AppearancePreset::LogoWatermark {
            assert!(tail.contains("/SMask") && tail.contains("/ExtGState"));
        }
        assert!(tail.contains("/ContactInfo (alice@example.com, +49 30 1234567)"));
        current = out.pdf;
    }
    let report = verify_pdf(&current).unwrap();
    assert_eq!(report.signatures.len(), AppearancePreset::ALL.len());
    assert!(
        report.all_valid(),
        "{:?}",
        report
            .signatures
            .iter()
            .map(|s| &s.notes)
            .collect::<Vec<_>>()
    );
}

#[test]
fn logo_preset_without_logo_is_rejected() {
    let pdf = sample_pdf(false);
    let (_, alice) = identity("Alice", KeyAlgorithm::EcdsaP256, "pw");
    let req = SignRequest {
        preset: AppearancePreset::LogoSide,
        ..visible(0, "x")
    };
    assert!(matches!(
        sign_pdf(&pdf, &alice, &req).unwrap_err(),
        SignerError::Signing(_)
    ));
}

#[test]
fn appearance_date_has_milliseconds() {
    use chrono::TimeZone;
    let pdf = sample_pdf(false);
    let (_, alice) = identity("Alice", KeyAlgorithm::EcdsaP256, "pw");
    let t = chrono::Utc.timestamp_millis_opt(1_795_000_000_123).unwrap();
    let req = SignRequest {
        signing_time: Some(t),
        ..visible(0, "x")
    };
    let out = sign_pdf(&pdf, &alice, &req).unwrap();
    let doc = lopdf::Document::load_mem(&out.pdf).unwrap();
    let found = doc.objects.values().any(|o| match o {
        lopdf::Object::Stream(s) => String::from_utf8_lossy(&s.content).contains(".123Z"),
        _ => false,
    });
    assert!(found, "appearance stream shows the milliseconds");
}

#[test]
fn standard_style_is_default_and_lock_option_certifies_with_p1() {
    assert_eq!(AppearancePreset::default(), AppearancePreset::Standard);
    let pdf = sample_pdf(false);
    let (_, alice) = identity("Alice Example", KeyAlgorithm::Rsa2048, "pw");
    let (_, bob) = identity("Bob", KeyAlgorithm::EcdsaP256, "pw");
    let req = SignRequest {
        docmdp_permission: 1,
        local_time: true,
        ..visible(0, "Final")
    };
    let out = sign_pdf(&pdf, &alice, &req).unwrap();
    let report = verify_pdf(&out.pdf).unwrap();
    assert_eq!(report.docmdp_permission, Some(1));
    assert_eq!(report.signatures[0].certification, Some(1));
    assert!(report.all_valid());
    // A locked document refuses further signatures.
    assert!(matches!(
        sign_pdf(&out.pdf, &bob, &visible(1, "x")).unwrap_err(),
        SignerError::DocumentLocked
    ));
}

#[test]
fn certificate_details_and_changed_pages_are_reported() {
    let pdf = sample_pdf(false);
    let (_, alice) = identity("Alice Example", KeyAlgorithm::Rsa2048, "pw");
    let signed = sign_pdf(&pdf, &alice, &visible(0, "Author")).unwrap().pdf;
    let report = verify_pdf(&signed).unwrap();
    let cert = report.signatures[0]
        .certificate
        .as_ref()
        .expect("certificate details");
    assert!(cert.subject.contains("CN=Alice Example"));
    assert_eq!(cert.public_key, "RSA 2048-bit");
    assert_eq!(cert.signature_algorithm, "SHA-256 with RSA");
    assert_eq!(cert.sha256_fingerprint.len(), 32 * 3 - 1);
    assert!(report.signatures[0].changed_pages.is_empty());

    // Replace page 1's content in an unsigned revision: only page 1 is flagged.
    let doc = lopdf::Document::load_mem(&signed).unwrap();
    let page_id = *doc.get_pages().get(&1).unwrap();
    let content_id = doc.get_page_contents(page_id)[0];
    let mut objects = std::collections::BTreeMap::new();
    objects.insert(
        content_id,
        lopdf::Object::Stream(lopdf::Stream::new(
            lopdf::Dictionary::new(),
            b"BT ET".to_vec(),
        )),
    );
    let mut forged = signed.clone();
    forged.extend(append_unsigned_update(&signed, &doc, &objects));
    let report = verify_pdf(&forged).unwrap();
    assert_eq!(report.signatures[0].changed_pages, vec![0]);
}

/// The CMS of the last signature in `pdf`, cut at its DER length.
fn last_cms(pdf: &[u8]) -> Vec<u8> {
    let key = b"/ByteRange [";
    let at = pdf.windows(key.len()).rposition(|w| w == key).unwrap();
    let text = String::from_utf8_lossy(&pdf[at + key.len()..at + key.len() + 60]).into_owned();
    let n: Vec<usize> = text
        .split(']')
        .next()
        .unwrap()
        .split_whitespace()
        .map(|v| v.parse().unwrap())
        .collect();
    let gap = &pdf[n[0] + n[1]..n[2]];
    let digits: Vec<u8> = gap.iter().copied().filter(u8::is_ascii_hexdigit).collect();
    let raw: Vec<u8> = digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap())
        .collect();
    assert_eq!((raw[0], raw[1]), (0x30, 0x82), "long-form SEQUENCE");
    let len = 4 + ((raw[2] as usize) << 8 | raw[3] as usize);
    raw[..len].to_vec()
}

/// A signature value that ends in a zero byte is indistinguishable from the
/// zero padding of `/Contents` unless the DER length is honoured. Roughly
/// one signature in 256 is like that; it must verify like any other.
#[test]
fn signature_ending_in_a_zero_byte_verifies() {
    use chrono::TimeZone;
    let pdf = sample_pdf(false);
    let (_, alice) = identity("Alice Example", KeyAlgorithm::EcdsaP256, "pw");
    let start = chrono::Utc.timestamp_millis_opt(1_795_000_000_000).unwrap();
    let signed = (0..20_000)
        .map(|i| {
            let req = SignRequest {
                signing_time: Some(start + chrono::Duration::milliseconds(i)),
                ..visible(0, "x")
            };
            sign_pdf(&pdf, &alice, &req).unwrap().pdf
        })
        .find(|out| last_cms(out).last() == Some(&0))
        .expect("a signature ending in 00 within 20,000 attempts");
    let report = verify_pdf(&signed).unwrap();
    assert_eq!(report.signatures.len(), 1);
    let sig = &report.signatures[0];
    assert_eq!(sig.status, SignatureStatus::Valid, "{:?}", sig.notes);
    assert_eq!(sig.signer_cn, "Alice Example");
    assert!(sig.self_signed && sig.certificate.is_some());

    // Changing a signed byte of such a file is still detected.
    let mut bad = signed.clone();
    let at = marker_offset(&bad);
    bad[at] ^= 0x01;
    assert!(!verify_pdf(&bad).unwrap().all_valid());
}
