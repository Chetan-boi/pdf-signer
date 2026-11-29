//! Loading a signing identity (private key + certificate chain) from PKCS#12.

use std::path::Path;

use der::{Decode, Tag, Tagged};
use underskrift::error::CryptoError;
use underskrift::{CryptoSigner, DigestAlgorithm, SignatureAlgorithm, SoftwareSigner};
use x509_cert::name::Name;
use x509_cert::Certificate;

use crate::error::{Result, SignerError};

const OID_COMMON_NAME: &str = "2.5.4.3";
const OID_ORGANIZATION: &str = "2.5.4.10";
const OID_EMAIL: &str = "1.2.840.113549.1.9.1";

/// A private key and certificate ready to sign with.
pub struct SigningIdentity {
    pub(crate) signer: Box<dyn CryptoSigner>,
    /// Subject common name (CN) of the signing certificate.
    pub common_name: String,
    /// Subject organisation (O), if present.
    pub organization: Option<String>,
    /// Subject e-mail address, if present.
    pub email: Option<String>,
    /// Certificate validity end, formatted as ISO-8601 UTC.
    pub not_after: String,
}

impl std::fmt::Debug for SigningIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SigningIdentity")
            .field("common_name", &self.common_name)
            .field("organization", &self.organization)
            .field("not_after", &self.not_after)
            .finish_non_exhaustive()
    }
}

impl SigningIdentity {
    /// Load a `.p12` / `.pfx` file from disk.
    pub fn from_p12_file(path: impl AsRef<Path>, password: &str) -> Result<Self> {
        let data = std::fs::read(path)?;
        Self::from_p12_bytes(&data, password)
    }

    /// Load a PKCS#12 blob.
    ///
    /// A wrong password is reported as [`SignerError::BadPassword`] rather than a
    /// generic parse failure, so UIs can prompt the user again.
    pub fn from_p12_bytes(data: &[u8], password: &str) -> Result<Self> {
        let pfx = p12::PFX::parse(data).map_err(|_| {
            SignerError::InvalidCertificate(
                "the file is not a PKCS#12 (.p12/.pfx) container".into(),
            )
        })?;
        if !pfx.verify_mac(password) {
            return Err(SignerError::BadPassword);
        }
        let signer: Box<dyn CryptoSigner> = match EcdsaSigner::from_pfx(&pfx, password)? {
            Some(ec) => Box::new(ec),
            None => Box::new(
                SoftwareSigner::from_pkcs12_data(data, password).map_err(|e| {
                    SignerError::InvalidCertificate(format!(
                        "{e}. Supported keys are RSA and ECDSA P-256/P-384."
                    ))
                })?,
            ),
        };
        let cert = Certificate::from_der(signer.certificate_der()).map_err(|e| {
            SignerError::InvalidCertificate(format!("malformed X.509 certificate: {e}"))
        })?;
        let subject = &cert.tbs_certificate.subject;
        let common_name =
            name_attr(subject, OID_COMMON_NAME).unwrap_or_else(|| subject.to_string());
        let not_after = chrono::DateTime::<chrono::Utc>::from(
            cert.tbs_certificate.validity.not_after.to_system_time(),
        )
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
        Ok(Self {
            organization: name_attr(subject, OID_ORGANIZATION),
            email: name_attr(subject, OID_EMAIL),
            signer,
            common_name,
            not_after,
        })
    }

    /// DER encoding of the signing certificate.
    pub fn certificate_der(&self) -> &[u8] {
        self.signer.certificate_der()
    }
}

/// Extract the first attribute with `oid` from an X.509 name as a string.
pub(crate) fn name_attr(name: &Name, oid: &str) -> Option<String> {
    for rdn in name.0.iter() {
        for atv in rdn.0.iter() {
            if atv.oid.to_string() == oid {
                let raw = atv.value.value();
                return Some(match atv.value.tag() {
                    Tag::BmpString => {
                        let units: Vec<u16> = raw
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|c| u16::from_be_bytes(*c))
                            .collect();
                        String::from_utf16_lossy(&units)
                    }
                    _ => String::from_utf8_lossy(raw).into_owned(),
                });
            }
        }
    }
    None
}

/// Common name of a DER certificate (falls back to the full subject DN).
pub(crate) fn cert_common_name(cert_der: &[u8]) -> Option<String> {
    let cert = Certificate::from_der(cert_der).ok()?;
    let subject = &cert.tbs_certificate.subject;
    Some(name_attr(subject, OID_COMMON_NAME).unwrap_or_else(|| subject.to_string()))
}

enum EcKey {
    P256(p256::ecdsa::SigningKey),
    P384(p384::ecdsa::SigningKey),
}

/// ECDSA signer that signs the CMS signed-attributes digest as a *prehash*.
///
/// `underskrift`'s `SoftwareSigner` passes the digest to `Signer::sign`, which
/// hashes it a second time and yields signatures no other verifier accepts.
/// RSA keys are unaffected and still use `SoftwareSigner`.
struct EcdsaSigner {
    key: EcKey,
    chain: Vec<Vec<u8>>,
}

impl EcdsaSigner {
    /// Returns `Ok(None)` when the key in the container is not an EC key.
    fn from_pfx(pfx: &p12::PFX, password: &str) -> Result<Option<Self>> {
        use p256::pkcs8::DecodePrivateKey;
        let keys = pfx.key_bags(password).map_err(|e| {
            SignerError::InvalidCertificate(format!("cannot decrypt the private key: {e:?}"))
        })?;
        let key_der = keys.into_iter().next().ok_or_else(|| {
            SignerError::InvalidCertificate("the file contains no private key".into())
        })?;
        let key = if let Ok(k) = p256::ecdsa::SigningKey::from_pkcs8_der(&key_der) {
            EcKey::P256(k)
        } else if let Ok(k) = p384::ecdsa::SigningKey::from_pkcs8_der(&key_der) {
            EcKey::P384(k)
        } else {
            return Ok(None);
        };
        let chain = pfx.cert_x509_bags(password).map_err(|e| {
            SignerError::InvalidCertificate(format!("cannot read the certificates: {e:?}"))
        })?;
        if chain.is_empty() {
            return Err(SignerError::InvalidCertificate(
                "the file contains no certificate".into(),
            ));
        }
        Ok(Some(Self { key, chain }))
    }
}

impl CryptoSigner for EcdsaSigner {
    fn sign_hash(&self, hash: &[u8]) -> std::result::Result<Vec<u8>, CryptoError> {
        use p256::ecdsa::signature::hazmat::PrehashSigner;
        let fail = |e: p256::ecdsa::Error| CryptoError::SigningFailed(e.to_string());
        Ok(match &self.key {
            EcKey::P256(k) => {
                let sig: p256::ecdsa::Signature = k.sign_prehash(hash).map_err(fail)?;
                sig.to_der().as_bytes().to_vec()
            }
            EcKey::P384(k) => {
                let sig: p384::ecdsa::Signature = k.sign_prehash(hash).map_err(fail)?;
                sig.to_der().as_bytes().to_vec()
            }
        })
    }

    fn certificate_der(&self) -> &[u8] {
        &self.chain[0]
    }

    fn certificate_chain_der(&self) -> Vec<&[u8]> {
        self.chain.iter().map(Vec::as_slice).collect()
    }

    fn digest_algorithm(&self) -> DigestAlgorithm {
        match self.key {
            EcKey::P256(_) => DigestAlgorithm::Sha256,
            EcKey::P384(_) => DigestAlgorithm::Sha384,
        }
    }

    fn signature_algorithm(&self) -> SignatureAlgorithm {
        match self.key {
            EcKey::P256(_) => SignatureAlgorithm::EcdsaP256,
            EcKey::P384(_) => SignatureAlgorithm::EcdsaP384,
        }
    }
}
