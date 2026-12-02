//! Signature verification.
//!
//! Cryptographic checks (ByteRange digest, CMS signature, ESS signing
//! certificate, chain building) are delegated to `underskrift`. On top of that,
//! every signature's revision is re-opened and its page content compared with
//! the final document, so content edits appended after a signature (or not
//! permitted by a DocMDP certification) are reported as tampering.

use std::collections::{BTreeMap, HashSet};

use der::{Decode, Encode};
use lopdf::{Dictionary, Document, Object};
use underskrift::trust::{TrustStore, TrustStoreSet};
use underskrift::verify::extractor::{self, ExtractedSignature};
use underskrift::verify::{
    chain_verify, cms_verify, integrity, CryptoValidity, SignatureVerificationResult,
    SignatureVerifier,
};
use underskrift::DigestAlgorithm;

use crate::error::{Result, SignerError};
use crate::identity::cert_common_name;
use crate::incremental::decode_text_string;
use crate::pdfinfo::{self, resolve_array, resolve_dict, PageGeometry};

/// Outcome for one signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatureStatus {
    /// Cryptographically intact and the signed content is unchanged.
    Valid,
    /// The signed bytes or the signed page content were altered.
    Tampered,
    /// The signature could not be checked (malformed or unsupported).
    Invalid,
}

impl SignatureStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Valid => "Valid",
            Self::Tampered => "Tampered",
            Self::Invalid => "Invalid",
        }
    }
}

/// Everything known about one signature.
#[derive(Debug, Clone)]
pub struct SignatureInfo {
    pub field_name: String,
    pub status: SignatureStatus,
    /// Common name from the signing certificate (falls back to `/Name`).
    pub signer_cn: String,
    /// Full subject distinguished name of the signing certificate.
    pub signer_subject: Option<String>,
    /// Signing time claimed in `/M`, as ISO-8601 UTC.
    pub signing_time: Option<String>,
    pub reason: Option<String>,
    pub location: Option<String>,
    /// `Some(P)` if this is the certification (DocMDP) signature.
    pub certification: Option<u8>,
    /// Zero-based page of the widget, if it is placed on a page.
    pub page: Option<u32>,
    /// Widget rectangle `[llx, lly, urx, ury]`; `None` for invisible signatures.
    pub rect: Option<[f64; 4]>,
    /// The ByteRange digest and the CMS signature both verify.
    pub crypto_ok: bool,
    /// The signature covers the whole file (no later revisions).
    pub covers_whole_document: bool,
    /// Page content differs between this signature's revision and the final file.
    pub content_modified_after: bool,
    /// The certificate chains to a supplied trust anchor.
    pub trusted: bool,
    pub self_signed: bool,
    /// End offset of the signed revision.
    pub revision_end: usize,
    pub sub_filter: String,
    /// Zero-based pages whose content differs between this signature's
    /// revision and the final file (the "tamper locator").
    pub changed_pages: Vec<u32>,
    /// Details of the signing certificate, when it could be read.
    pub certificate: Option<CertificateDetails>,
    /// Human-readable details, problems first.
    pub notes: Vec<String>,
}

/// Human-readable details of a signing certificate.
#[derive(Debug, Clone, Default)]
pub struct CertificateDetails {
    pub subject: String,
    pub issuer: String,
    /// Serial number as colon-separated hex.
    pub serial: String,
    pub not_before: String,
    pub not_after: String,
    /// SHA-256 of the DER certificate, colon-separated hex.
    pub sha256_fingerprint: String,
    /// e.g. "RSA 2048-bit" or "ECDSA P-256".
    pub public_key: String,
    /// e.g. "SHA-256 with RSA".
    pub signature_algorithm: String,
    /// The DER encoding, for exporting the certificate.
    pub der: Vec<u8>,
}

impl CertificateDetails {
    /// Parse a DER certificate. `sig_alg_oid` is the CMS signature algorithm.
    pub fn from_der(der: &[u8], sig_alg_oid: Option<&str>) -> Option<Self> {
        use sha2::{Digest, Sha256};
        let cert = x509_cert::Certificate::from_der(der).ok()?;
        let tbs = &cert.tbs_certificate;
        let hex = |b: &[u8]| {
            b.iter()
                .map(|x| format!("{x:02X}"))
                .collect::<Vec<_>>()
                .join(":")
        };
        let time = |t: &x509_cert::time::Time| {
            chrono::DateTime::<chrono::Utc>::from(t.to_system_time())
                .format("%Y-%m-%d %H:%M:%S UTC")
                .to_string()
        };
        let spki = &tbs.subject_public_key_info;
        let key_oid = spki.algorithm.oid.to_string();
        let public_key = match key_oid.as_str() {
            "1.2.840.113549.1.1.1" => {
                // Modulus size from the DER RSAPublicKey: good enough for display.
                let bits = spki.subject_public_key.raw_bytes().len().saturating_sub(14) * 8;
                let nominal = [1024usize, 2048, 3072, 4096, 8192]
                    .into_iter()
                    .min_by_key(|n: &usize| n.abs_diff(bits))
                    .unwrap_or(bits);
                format!("RSA {nominal}-bit")
            }
            "1.2.840.10045.2.1" => {
                let curve = spki
                    .algorithm
                    .parameters
                    .as_ref()
                    .and_then(|p| p.decode_as::<der::asn1::ObjectIdentifier>().ok())
                    .map(|o| o.to_string());
                match curve.as_deref() {
                    Some("1.2.840.10045.3.1.7") => "ECDSA P-256".into(),
                    Some("1.3.132.0.34") => "ECDSA P-384".into(),
                    Some("1.3.132.0.35") => "ECDSA P-521".into(),
                    _ => "ECDSA".into(),
                }
            }
            "1.3.101.112" => "Ed25519".into(),
            other => other.to_string(),
        };
        let signature_algorithm = match sig_alg_oid.unwrap_or_default() {
            "1.2.840.113549.1.1.11" => "SHA-256 with RSA".into(),
            "1.2.840.113549.1.1.12" => "SHA-384 with RSA".into(),
            "1.2.840.113549.1.1.13" => "SHA-512 with RSA".into(),
            "1.2.840.113549.1.1.10" => "RSASSA-PSS".into(),
            "1.2.840.113549.1.1.1" => "RSA (PKCS #1 v1.5)".into(),
            "1.2.840.10045.4.3.2" => "ECDSA with SHA-256".into(),
            "1.2.840.10045.4.3.3" => "ECDSA with SHA-384".into(),
            "1.2.840.10045.4.3.4" => "ECDSA with SHA-512".into(),
            "" => "unknown".into(),
            other => other.to_string(),
        };
        Some(Self {
            subject: tbs.subject.to_string(),
            issuer: tbs.issuer.to_string(),
            serial: hex(tbs.serial_number.as_bytes()),
            not_before: time(&tbs.validity.not_before),
            not_after: time(&tbs.validity.not_after),
            sha256_fingerprint: hex(&Sha256::digest(der)),
            public_key,
            signature_algorithm,
            der: der.to_vec(),
        })
    }
}

/// Verification result for a whole document.
#[derive(Debug, Clone, Default)]
pub struct VerificationReport {
    /// Signatures in the order they were applied.
    pub signatures: Vec<SignatureInfo>,
    /// DocMDP permission of the certification signature, if any.
    pub docmdp_permission: Option<u8>,
    /// Bytes exist after the last signed revision.
    pub unsigned_changes_after_last_signature: bool,
}

impl VerificationReport {
    pub fn all_valid(&self) -> bool {
        !self.signatures.is_empty()
            && self
                .signatures
                .iter()
                .all(|s| s.status == SignatureStatus::Valid)
    }
}

/// Verify all signatures without any trust anchors (trust is reported as unknown).
pub fn verify_pdf(pdf: &[u8]) -> Result<VerificationReport> {
    verify_pdf_with_trust(pdf, &[])
}

/// Verify all signatures, treating the given DER certificates as trust anchors.
pub fn verify_pdf_with_trust(
    pdf: &[u8],
    trust_anchors_der: &[Vec<u8>],
) -> Result<VerificationReport> {
    let doc = match Document::load_mem(pdf) {
        Ok(d) => d,
        Err(e) if pdfinfo::looks_encrypted(pdf) => {
            let _ = e;
            return Err(SignerError::EncryptedPdf);
        }
        Err(e) => return Err(SignerError::InvalidPdf(e.to_string())),
    };
    let state = pdfinfo::signature_state(&doc);
    let mut report = VerificationReport {
        docmdp_permission: state.docmdp_permission,
        ..Default::default()
    };

    let extracted =
        extractor::extract_signatures(pdf).map_err(|e| SignerError::Verify(e.to_string()))?;
    if extracted.is_empty() {
        return Ok(report);
    }

    let mut store = TrustStore::new();
    for der in trust_anchors_der {
        store
            .add_der_certificate(der)
            .map_err(|e| SignerError::Verify(format!("invalid trust anchor: {e}")))?;
    }
    let trust = TrustStoreSet::new().with_sig_store(store);
    let results = SignatureVerifier::new(&trust)
        .verify_pdf(pdf)
        .map_err(|e| SignerError::Verify(e.to_string()))?;

    let fields = sig_fields(&doc);
    let final_fp = pdfinfo::content_fingerprint(&doc);
    let final_annots = non_widget_annots(&doc);
    let effective_len = trimmed_len(pdf);

    for (ext, res) in extracted.iter().zip(results.signatures.iter()) {
        let field = fields.get(&ext.field_name);
        let crypto = recheck_truncated_cms(pdf, ext, res, trust.sig())
            .unwrap_or_else(|| Crypto::from_result(res));
        report.signatures.push(assess(
            pdf,
            ext,
            &crypto,
            field,
            &final_fp,
            &final_annots,
            effective_len,
        ));
    }
    report.signatures.sort_by_key(|s| s.revision_end);
    report.unsigned_changes_after_last_signature = report
        .signatures
        .last()
        .is_some_and(|s| s.revision_end < effective_len);
    Ok(report)
}

/// The cryptographic verdict on one signature.
struct Crypto {
    integrity_ok: bool,
    integrity_issues: Vec<String>,
    digest_matches: bool,
    cryptographic_validity: CryptoValidity,
    ess_cert_id_match: Option<bool>,
    signer_cert_der: Option<Vec<u8>>,
    signer_name: Option<String>,
    signature_algorithm_oid: Option<String>,
    chain_trusted: bool,
}

impl Crypto {
    fn from_result(res: &SignatureVerificationResult) -> Self {
        Self {
            integrity_ok: res.integrity_ok,
            integrity_issues: res.integrity_issues.clone(),
            digest_matches: res.digest_matches,
            cryptographic_validity: res.cryptographic_validity.clone(),
            ess_cert_id_match: res.ess_cert_id_match,
            signer_cert_der: res.signer_cert_der.clone(),
            signer_name: res.signer_name.clone(),
            signature_algorithm_oid: res.signature_algorithm_oid.clone(),
            chain_trusted: res.chain_trusted,
        }
    }
}

/// The CMS structure of a signature exactly as stored in `/Contents`: the
/// hex string between the two signed byte ranges, cut at the length its DER
/// header declares (the rest is the zero padding of the placeholder).
fn exact_cms(pdf: &[u8], byte_range: &[usize; 4]) -> Option<Vec<u8>> {
    let gap = pdf.get(byte_range[0].checked_add(byte_range[1])?..byte_range[2])?;
    let hex_digits: Vec<u8> = gap.iter().copied().filter(u8::is_ascii_hexdigit).collect();
    let raw = hex::decode(hex_digits.get(..hex_digits.len() & !1)?).ok()?;
    // SEQUENCE with a definite length.
    if *raw.first()? != 0x30 {
        return None;
    }
    let first = *raw.get(1)? as usize;
    let (header, content) = if first < 0x80 {
        (2, first)
    } else {
        let n = first & 0x7F;
        if n == 0 || n > 4 {
            return None;
        }
        let len = raw
            .get(2..2 + n)?
            .iter()
            .fold(0usize, |acc, b| (acc << 8) | *b as usize);
        (2 + n, len)
    };
    raw.get(..header.checked_add(content)?).map(<[u8]>::to_vec)
}

/// Verify a signature again when the extractor shortened its CMS.
///
/// `underskrift` removes the zero padding of `/Contents` by dropping every
/// trailing zero byte, which also drops a signature value that happens to
/// end in `00` (about one signature in 256). The shortened structure no
/// longer parses and a valid signature would be reported as altered, so
/// such signatures are verified here from the exact bytes.
fn recheck_truncated_cms(
    pdf: &[u8],
    ext: &ExtractedSignature,
    res: &SignatureVerificationResult,
    trust: Option<&TrustStore>,
) -> Option<Crypto> {
    let cms = exact_cms(pdf, &ext.byte_range)?;
    if cms.len() <= ext.cms_bytes.len() {
        return None;
    }
    let sha256 = DigestAlgorithm::Sha256;
    let hash = integrity::compute_byte_range_hash(pdf, &ext.byte_range, sha256);
    let mut cms_result = cms_verify::verify_cms(&cms, &hash).ok()?;
    if let Some(alg) = cms_result.digest_algorithm.filter(|a| *a != sha256) {
        let hash = integrity::compute_byte_range_hash(pdf, &ext.byte_range, alg);
        cms_result = cms_verify::verify_cms(&cms, &hash).ok()?;
    }
    let cryptographic_validity = if !cms_result.signature_valid {
        CryptoValidity::Invalid(
            cms_result
                .issues
                .iter()
                .find(|i| i.contains("signature"))
                .cloned()
                .unwrap_or_else(|| "unknown".into()),
        )
    } else if !cms_result.algorithm_protection_ok {
        CryptoValidity::Invalid("CMS Algorithm Protection mismatch (RFC 6211)".into())
    } else {
        CryptoValidity::Valid
    };
    let cert = cms_result.signer_certificate.as_ref();
    let chain_trusted = match (cert, trust) {
        (Some(c), Some(store)) => {
            chain_verify::verify_chain(c, &cms_result.embedded_certificates, store).trusted
        }
        _ => false,
    };
    Some(Crypto {
        integrity_ok: res.integrity_ok,
        integrity_issues: res.integrity_issues.clone(),
        digest_matches: cms_result.digest_matches,
        cryptographic_validity,
        ess_cert_id_match: cms_result.ess_cert_id_match,
        signer_cert_der: cert.and_then(|c| c.to_der().ok()),
        signer_name: cert.map(|c| c.tbs_certificate.subject.to_string()),
        signature_algorithm_oid: cms_result.signature_algorithm_oid.clone(),
        chain_trusted,
    })
}

fn assess(
    pdf: &[u8],
    ext: &ExtractedSignature,
    res: &Crypto,
    field: Option<&SigField>,
    final_fp: &[[u8; 32]],
    final_annots: &[usize],
    effective_len: usize,
) -> SignatureInfo {
    let mut notes = Vec::new();
    let br = ext.byte_range;
    let revision_end = br[2].saturating_add(br[3]);
    let crypto_valid = res.cryptographic_validity == CryptoValidity::Valid;
    let crypto_ok = res.integrity_ok && res.digest_matches && crypto_valid;

    let mut status = if crypto_ok {
        SignatureStatus::Valid
    } else if res.integrity_ok && !res.digest_matches {
        notes.push("The signed bytes do not match the signature's message digest: the document was altered.".into());
        SignatureStatus::Tampered
    } else if !res.integrity_ok {
        notes.push("The ByteRange is malformed or does not match the file.".into());
        notes.extend(res.integrity_issues.iter().cloned());
        SignatureStatus::Tampered
    } else {
        if let CryptoValidity::Invalid(why) | CryptoValidity::UnknownAlgorithm(why) =
            &res.cryptographic_validity
        {
            notes.push(format!("The CMS signature does not verify: {why}"));
        }
        SignatureStatus::Invalid
    };

    // PAdES binds the signer certificate through ESS signingCertificateV2; a
    // mismatch means the certificate was substituted.
    if res.ess_cert_id_match == Some(false) && status == SignatureStatus::Valid {
        notes.push("The signing certificate does not match the certificate reference in the signature (ESS signingCertificateV2).".into());
        status = SignatureStatus::Invalid;
    }

    // ---- Revision comparison --------------------------------------------------
    let certification = field.and_then(|f| f.docmdp);
    let covers_whole_document = revision_end >= effective_len;
    let mut content_modified_after = false;
    let mut changed_pages = Vec::new();
    if revision_end <= pdf.len() && !covers_whole_document {
        match Document::load_mem(&pdf[..revision_end]) {
            Ok(rev) => {
                let rev_fp = pdfinfo::content_fingerprint(&rev);
                if rev_fp != final_fp {
                    content_modified_after = true;
                    changed_pages = (0..final_fp.len().max(rev_fp.len()))
                        .filter(|&i| rev_fp.get(i) != final_fp.get(i))
                        .filter(|&i| i < final_fp.len())
                        .map(|i| i as u32)
                        .collect();
                    let pages = changed_pages
                        .iter()
                        .map(|p| (p + 1).to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    notes.push(if rev_fp.len() != final_fp.len() {
                        format!("Pages were added or removed after this signature was applied (now {} pages, signed {}).", final_fp.len(), rev_fp.len())
                    } else {
                        format!("Page content was changed after this signature was applied (page {pages}).")
                    });
                }
                if certification == Some(1) {
                    notes.push("The document was changed although the certification allows no changes (DocMDP P=1).".into());
                    content_modified_after = true;
                } else if certification == Some(2) && non_widget_annots(&rev) != final_annots {
                    notes.push("Comments/annotations were added, which the certification (DocMDP P=2) does not permit.".into());
                    content_modified_after = true;
                }
            }
            Err(e) => notes.push(format!("The signed revision could not be re-opened: {e}")),
        }
    }
    if content_modified_after && status == SignatureStatus::Valid {
        status = SignatureStatus::Tampered;
    }

    // ---- Identity and trust --------------------------------------------------
    let signer_cn = res
        .signer_cert_der
        .as_deref()
        .and_then(cert_common_name)
        .or_else(|| field.and_then(|f| f.name.clone()))
        .or_else(|| ext.signer_name.clone())
        .unwrap_or_else(|| "Unknown signer".into());
    let self_signed = res
        .signer_cert_der
        .as_deref()
        .and_then(|d| x509_cert::Certificate::from_der(d).ok())
        .is_some_and(|c| c.tbs_certificate.subject == c.tbs_certificate.issuer);
    let trusted = res.chain_trusted;

    if status == SignatureStatus::Valid {
        notes.push(if covers_whole_document {
            "Signed content is intact; the signature covers the entire document.".into()
        } else {
            "Signed content is intact; later revisions only add signatures or form data.".into()
        });
    }
    if let Some(p) = certification {
        notes.push(format!(
            "Certification signature (DocMDP P={p}: {}).",
            docmdp_label(p)
        ));
    }
    if trusted {
        notes.push("The certificate chains to a trusted anchor.".into());
    } else if self_signed {
        notes.push("Self-signed certificate: the signer's identity has not been verified by a certificate authority.".into());
    } else {
        notes.push("The certificate does not chain to a trusted anchor.".into());
    }

    SignatureInfo {
        field_name: ext.field_name.clone(),
        status,
        signer_cn,
        signer_subject: res.signer_name.clone(),
        signing_time: field
            .and_then(|f| f.m.as_deref())
            .or(ext.signing_time.as_deref())
            .and_then(parse_pdf_date),
        reason: field.and_then(|f| f.reason.clone()),
        location: field.and_then(|f| f.location.clone()),
        certification,
        page: field.and_then(|f| f.page),
        rect: field.and_then(|f| f.rect),
        crypto_ok,
        covers_whole_document,
        content_modified_after,
        trusted,
        self_signed,
        revision_end,
        sub_filter: format!("{:?}", ext.signature_type),
        changed_pages,
        certificate: res
            .signer_cert_der
            .as_deref()
            .and_then(|d| CertificateDetails::from_der(d, res.signature_algorithm_oid.as_deref())),
        notes,
    }
}

pub fn docmdp_label(p: u8) -> &'static str {
    match p {
        1 => "no changes allowed",
        2 => "form filling and signing allowed",
        _ => "form filling, signing and commenting allowed",
    }
}

/// Signature field metadata gathered from the final document.
#[derive(Debug, Clone, Default)]
struct SigField {
    name: Option<String>,
    m: Option<String>,
    reason: Option<String>,
    location: Option<String>,
    docmdp: Option<u8>,
    page: Option<u32>,
    rect: Option<[f64; 4]>,
}

fn sig_fields(doc: &Document) -> BTreeMap<String, SigField> {
    let mut out = BTreeMap::new();
    let Ok(catalog) = doc.catalog() else {
        return out;
    };
    let Some(af) = resolve_dict(doc, catalog.get(b"AcroForm").ok()) else {
        return out;
    };
    let Some(fields) = resolve_array(doc, af.get(b"Fields").ok()) else {
        return out;
    };

    // Map widget object id -> page index.
    let mut widget_page = BTreeMap::new();
    for (i, (_, page_id)) in doc.get_pages().iter().enumerate() {
        if let Ok(page) = doc.get_dictionary(*page_id) {
            if let Some(annots) = resolve_array(doc, page.get(b"Annots").ok()) {
                for a in annots {
                    if let Object::Reference(id) = a {
                        widget_page.insert(*id, i as u32);
                    }
                }
            }
        }
    }

    for f in fields {
        let Object::Reference(fid) = f else { continue };
        let Ok(d) = doc.get_dictionary(*fid) else {
            continue;
        };
        if d.get(b"FT").ok().and_then(|n| n.as_name().ok()) != Some(b"Sig".as_slice()) {
            continue;
        }
        let name = text(d, b"T").unwrap_or_default();
        let Some(sig) = resolve_dict(doc, d.get(b"V").ok()) else {
            continue;
        };
        let rect = d
            .get(b"Rect")
            .ok()
            .and_then(|r| rect4(doc, r))
            .filter(|r| r[2] - r[0] > 0.5 && r[3] - r[1] > 0.5);
        let page = widget_page.get(fid).copied().or_else(|| {
            let p = d.get(b"P").ok()?.as_reference().ok()?;
            doc.get_pages()
                .values()
                .position(|id| *id == p)
                .map(|i| i as u32)
        });
        out.insert(
            name,
            SigField {
                name: text(sig, b"Name"),
                m: text(sig, b"M"),
                reason: text(sig, b"Reason"),
                location: text(sig, b"Location"),
                docmdp: pdfinfo::docmdp_p_of_sig(doc, sig),
                page,
                rect,
            },
        );
    }
    out
}

fn text(d: &Dictionary, key: &[u8]) -> Option<String> {
    d.get(key)
        .ok()?
        .as_str()
        .ok()
        .map(decode_text_string)
        .filter(|s| !s.is_empty())
}

fn rect4(doc: &Document, o: &Object) -> Option<[f64; 4]> {
    let arr = resolve_array(doc, Some(o))?;
    if arr.len() != 4 {
        return None;
    }
    let mut v = [0.0; 4];
    for (i, x) in arr.iter().enumerate() {
        v[i] = match x {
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

/// Number of non-widget annotations on each page.
fn non_widget_annots(doc: &Document) -> Vec<usize> {
    doc.get_pages()
        .values()
        .map(|pid| {
            let Ok(page) = doc.get_dictionary(*pid) else {
                return 0;
            };
            let Some(annots) = resolve_array(doc, page.get(b"Annots").ok()) else {
                return 0;
            };
            let mut seen = HashSet::new();
            annots
                .iter()
                .filter(|a| match a {
                    Object::Reference(id) => seen.insert(*id),
                    _ => true,
                })
                .filter_map(|a| resolve_dict(doc, Some(a)))
                .filter(|d| {
                    let st = d.get(b"Subtype").ok().and_then(|n| n.as_name().ok());
                    !matches!(st, Some(b"Widget") | Some(b"Link") | Some(b"Popup"))
                })
                .count()
        })
        .collect()
}

fn trimmed_len(pdf: &[u8]) -> usize {
    pdf.len()
        - pdf
            .iter()
            .rev()
            .take_while(|b| b.is_ascii_whitespace() || **b == 0)
            .count()
}

/// Convert a PDF date (`D:YYYYMMDDHHmmSS+HH'mm'`) to ISO-8601 UTC.
pub fn parse_pdf_date(s: &str) -> Option<String> {
    let s = s.trim().strip_prefix("D:").unwrap_or(s.trim());
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.len() < 4 {
        return None;
    }
    let field = |a: usize, b: usize, d: u32| -> u32 {
        digits.get(a..b).and_then(|x| x.parse().ok()).unwrap_or(d)
    };
    let (y, mo, d, h, mi, se) = (
        field(0, 4, 0) as i32,
        field(4, 6, 1),
        field(6, 8, 1),
        field(8, 10, 0),
        field(10, 12, 0),
        field(12, 14, 0),
    );
    let naive = chrono::NaiveDate::from_ymd_opt(y, mo, d)?.and_hms_opt(h, mi, se)?;
    let rest = &s[digits.len()..];
    let offset_min: i64 = match rest.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let nums: Vec<i64> = rest[1..]
                .split(|c: char| !c.is_ascii_digit())
                .filter(|p| !p.is_empty())
                .filter_map(|p| p.parse().ok())
                .collect();
            let m = nums.first().copied().unwrap_or(0) * 60 + nums.get(1).copied().unwrap_or(0);
            if sign == '-' {
                -m
            } else {
                m
            }
        }
        _ => 0,
    };
    let utc = naive - chrono::Duration::minutes(offset_min);
    Some(utc.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// Convenience used by the GUI: geometry of every page.
pub fn page_geometries(pdf: &[u8]) -> Result<Vec<PageGeometry>> {
    let doc = Document::load_mem(pdf)?;
    Ok(doc
        .get_pages()
        .values()
        .map(|id| PageGeometry::of(&doc, *id))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::parse_pdf_date;

    #[test]
    fn pdf_dates() {
        assert_eq!(
            parse_pdf_date("D:20261129101530+00'00'").unwrap(),
            "2026-11-29T10:15:30Z"
        );
        assert_eq!(
            parse_pdf_date("D:20261129121530+02'00'").unwrap(),
            "2026-11-29T10:15:30Z"
        );
        assert_eq!(
            parse_pdf_date("D:20261129051530-05'00").unwrap(),
            "2026-11-29T10:15:30Z"
        );
        assert_eq!(parse_pdf_date("D:2026").unwrap(), "2026-01-01T00:00:00Z");
    }
}
