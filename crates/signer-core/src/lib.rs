//! # signer-core
//!
//! PAdES (ETSI EN 319 142) / ISO 32000-1 digital signatures for PDF files.
//!
//! * Every signature is written as an **incremental update** appended after the
//!   existing `%%EOF`; the original bytes are never rewritten, so earlier
//!   signatures stay valid.
//! * The first signature **certifies** the document with DocMDP `P = 2`
//!   (form filling and further signatures allowed, content changes forbidden).
//! * Later signatures are **approval** signatures; they add a new revision of
//!   the AcroForm and page annotation list without touching the DocMDP data.
//! * Visible signatures get a vector appearance stream listing signer, date,
//!   reason and location.
//!
//! ```no_run
//! use signer_core::{sign_pdf, verify_pdf, SignRequest, SignatureRect, SigningIdentity};
//!
//! let id = SigningIdentity::from_p12_file("alice.p12", "secret")?;
//! let pdf = std::fs::read("contract.pdf")?;
//! let out = sign_pdf(&pdf, &id, &SignRequest {
//!     page: 0,
//!     rect: Some(SignatureRect { x: 72.0, y: 72.0, width: 220.0, height: 64.0 }),
//!     reason: Some("Approved".into()),
//!     location: Some("Berlin".into()),
//!     ..Default::default()
//! })?;
//! let report = verify_pdf(&out.pdf)?;
//! assert!(report.all_valid());
//! # Ok::<(), signer_core::SignerError>(())
//! ```

pub mod appearance;
pub mod edit;
pub mod error;
pub mod identity;
pub mod incremental;
pub mod keygen;
pub mod pdfinfo;
pub mod sign;
pub mod verify;

pub use appearance::{
    AppearanceOptions, AppearancePreset, AppearanceText, LogoImage, NamePosition,
};
pub use edit::{edit_pdf, extract_pages, Edit, EditOutcome, TextBox};
pub use error::{Result, SignerError};
pub use identity::SigningIdentity;
pub use keygen::{generate_self_signed_p12, KeyAlgorithm, KeygenOptions};
pub use pdfinfo::PageGeometry;
pub use sign::{sign_pdf, CertifyMode, SignOutcome, SignRequest, SignatureRect};
pub use verify::{
    page_geometries, verify_pdf, verify_pdf_with_trust, CertificateDetails, SignatureInfo,
    SignatureStatus, VerificationReport,
};

/// Inspect a PDF before signing: returns the number of pages, or a clean
/// error for encrypted or unreadable files.
pub fn inspect_pdf(pdf: &[u8]) -> Result<usize> {
    let doc = sign::load_document(pdf)?;
    Ok(doc.get_pages().len())
}
