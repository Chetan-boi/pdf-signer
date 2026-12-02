//! Error type shared by every public `signer-core` API.

use thiserror::Error;

/// Result alias used throughout the crate.
pub type Result<T> = std::result::Result<T, SignerError>;

/// Everything that can go wrong while signing, verifying or generating keys.
///
/// Each variant carries a message that is safe to show to an end user; the
/// GUI displays `to_string()` verbatim in its error dialogs.
#[derive(Debug, Error)]
pub enum SignerError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("The file is not a readable PDF document: {0}")]
    InvalidPdf(String),

    #[error(
        "This PDF is encrypted or password-protected. Remove the protection before signing \
         (signing would otherwise corrupt the encrypted objects)."
    )]
    EncryptedPdf,

    #[error(
        "This document is certified with \"no changes allowed\" (DocMDP P=1). \
         Adding another signature would invalidate the certification."
    )]
    DocumentLocked,

    #[error("Incorrect password for the certificate file.")]
    BadPassword,

    #[error("The certificate file could not be read: {0}")]
    InvalidCertificate(String),

    #[error("Page {page} does not exist (the document has {count} page(s)).")]
    PageOutOfRange { page: u32, count: u32 },

    #[error("Invalid signature rectangle: {0}")]
    InvalidRect(String),

    #[error("Signing failed: {0}")]
    Signing(String),

    #[error("Verification failed: {0}")]
    Verify(String),

    #[error("The image could not be read: {0}")]
    InvalidImage(String),

    #[error("Editing failed: {0}")]
    Edit(String),

    #[error("Certificate generation failed: {0}")]
    KeyGen(String),
}

impl From<lopdf::Error> for SignerError {
    fn from(e: lopdf::Error) -> Self {
        SignerError::InvalidPdf(e.to_string())
    }
}
