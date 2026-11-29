//! Self-signed certificate generation, exported as a PKCS#12 (`.p12`/`.pfx`) file.
//!
//! The generated certificates carry the key usages and extended key usages that
//! Adobe Acrobat expects of a document-signing certificate, so they can be
//! imported as a "Digital ID" and trusted manually for testing.

use rand_core::{OsRng, RngCore};
use rcgen::{
    CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair,
    KeyUsagePurpose, SerialNumber,
};
use rsa::pkcs8::EncodePrivateKey;
use rustls_pki_types::PrivatePkcs8KeyDer;

use crate::error::{Result, SignerError};

/// Key algorithm for a generated identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyAlgorithm {
    /// RSA 2048-bit with SHA-256 (maximum compatibility).
    #[default]
    Rsa2048,
    /// RSA 3072-bit with SHA-256.
    Rsa3072,
    /// ECDSA on NIST P-256 with SHA-256 (small and fast).
    EcdsaP256,
}

impl KeyAlgorithm {
    pub const ALL: [KeyAlgorithm; 3] = [Self::Rsa2048, Self::Rsa3072, Self::EcdsaP256];

    pub fn label(self) -> &'static str {
        match self {
            Self::Rsa2048 => "RSA 2048",
            Self::Rsa3072 => "RSA 3072",
            Self::EcdsaP256 => "ECDSA P-256",
        }
    }
}

impl std::str::FromStr for KeyAlgorithm {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "rsa" | "rsa2048" | "rsa-2048" => Ok(Self::Rsa2048),
            "rsa3072" | "rsa-3072" => Ok(Self::Rsa3072),
            "ecdsa" | "p256" | "ecdsa-p256" | "ec" => Ok(Self::EcdsaP256),
            other => Err(format!(
                "unknown key algorithm '{other}' (use rsa2048, rsa3072 or ecdsa-p256)"
            )),
        }
    }
}

/// Subject and validity of a generated certificate.
#[derive(Debug, Clone)]
pub struct KeygenOptions {
    pub common_name: String,
    pub organization: Option<String>,
    pub organizational_unit: Option<String>,
    /// Two-letter ISO country code.
    pub country: Option<String>,
    pub email: Option<String>,
    pub valid_days: u32,
    pub algorithm: KeyAlgorithm,
}

impl Default for KeygenOptions {
    fn default() -> Self {
        Self {
            common_name: "Test Signer".into(),
            organization: None,
            organizational_unit: None,
            country: None,
            email: None,
            valid_days: 365 * 3,
            algorithm: KeyAlgorithm::default(),
        }
    }
}

/// Generate a self-signed signing certificate and return it as PKCS#12 bytes,
/// protected with `password`.
pub fn generate_self_signed_p12(opts: &KeygenOptions, password: &str) -> Result<Vec<u8>> {
    let cn = opts.common_name.trim();
    if cn.is_empty() {
        return Err(SignerError::KeyGen(
            "the common name (CN) must not be empty".into(),
        ));
    }
    if opts.valid_days == 0 {
        return Err(SignerError::KeyGen(
            "validity must be at least one day".into(),
        ));
    }
    let kg = |e: rcgen::Error| SignerError::KeyGen(e.to_string());

    let key_pair = match opts.algorithm {
        KeyAlgorithm::Rsa2048 | KeyAlgorithm::Rsa3072 => {
            let bits = if opts.algorithm == KeyAlgorithm::Rsa2048 {
                2048
            } else {
                3072
            };
            let rsa_key = rsa::RsaPrivateKey::new(&mut OsRng, bits)
                .map_err(|e| SignerError::KeyGen(format!("RSA key generation: {e}")))?;
            let pkcs8 = rsa_key
                .to_pkcs8_der()
                .map_err(|e| SignerError::KeyGen(format!("PKCS#8 encoding: {e}")))?;
            let der = PrivatePkcs8KeyDer::from(pkcs8.as_bytes().to_vec());
            KeyPair::from_pkcs8_der_and_sign_algo(&der, &rcgen::PKCS_RSA_SHA256).map_err(kg)?
        }
        KeyAlgorithm::EcdsaP256 => {
            KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(kg)?
        }
    };

    let mut params = CertificateParams::new(Vec::<String>::new()).map_err(kg)?;
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, cn);
    if let Some(o) = non_empty(&opts.organization) {
        dn.push(DnType::OrganizationName, o);
    }
    if let Some(ou) = non_empty(&opts.organizational_unit) {
        dn.push(DnType::OrganizationalUnitName, ou);
    }
    if let Some(c) = non_empty(&opts.country) {
        if c.len() != 2 {
            return Err(SignerError::KeyGen(
                "country must be a two-letter ISO code".into(),
            ));
        }
        dn.push(DnType::CountryName, c.to_ascii_uppercase());
    }
    if let Some(email) = non_empty(&opts.email) {
        // PKCS#9 emailAddress, as Acrobat displays it.
        dn.push(
            DnType::CustomDnType(vec![1, 2, 840, 113549, 1, 9, 1]),
            email,
        );
        params
            .subject_alt_names
            .push(rcgen::SanType::Rfc822Name(email.try_into().map_err(kg)?));
    }
    params.distinguished_name = dn;
    params.is_ca = IsCa::ExplicitNoCa;
    params.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::ContentCommitment,
    ];
    params.extended_key_usages = vec![
        ExtendedKeyUsagePurpose::EmailProtection,
        // Microsoft Document Signing
        ExtendedKeyUsagePurpose::Other(vec![1, 3, 6, 1, 4, 1, 311, 10, 3, 12]),
        // Adobe Authentic Documents Trust
        ExtendedKeyUsagePurpose::Other(vec![1, 2, 840, 113583, 1, 1, 5]),
    ];
    let mut serial = [0u8; 16];
    OsRng.fill_bytes(&mut serial);
    serial[0] &= 0x7f; // keep the serial positive
    params.serial_number = Some(SerialNumber::from_slice(&serial));
    let now = time::OffsetDateTime::now_utc();
    params.not_before = now - time::Duration::minutes(10);
    params.not_after = now + time::Duration::days(i64::from(opts.valid_days));

    let cert = params.self_signed(&key_pair).map_err(kg)?;
    let key_der = key_pair.serialize_der();
    let pfx = p12::PFX::new(cert.der().as_ref(), &key_der, None, password, cn)
        .ok_or_else(|| SignerError::KeyGen("PKCS#12 encoding failed".into()))?;
    Ok(pfx.to_der())
}

fn non_empty(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty())
}
