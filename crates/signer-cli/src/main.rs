//! `pdf-signer` command-line interface: `keygen`, `sign`, `verify`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use serde::Serialize;
use signer_core::appearance::parse_hex_color;
use signer_core::{
    generate_self_signed_p12, sign_pdf, verify_pdf_with_trust, AppearanceOptions, AppearancePreset,
    CertifyMode, KeyAlgorithm, KeygenOptions, LogoImage, NamePosition, SignRequest, SignatureRect,
    SignatureStatus, SigningIdentity,
};

#[derive(Parser)]
#[command(
    name = "pdf-signer",
    version,
    about = "Sign and verify PDF documents with PAdES certificate signatures",
    long_about = "Sign and verify PDF documents with PAdES (ETSI.CAdES.detached) certificate signatures.\n\
                  The first signature certifies the document with DocMDP P=2; later signatures are\n\
                  appended as approval signatures in new incremental revisions."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Generate a self-signed signing certificate as a password-protected .p12 file
    Keygen(KeygenArgs),
    /// Sign a PDF (certify on first signature, approve afterwards)
    Sign(Box<SignArgs>),
    /// Verify every signature in a PDF
    Verify(VerifyArgs),
}

#[derive(Args)]
struct KeygenArgs {
    /// Subject common name, e.g. "Jane Doe"
    #[arg(long)]
    cn: String,
    /// Organisation (O)
    #[arg(long)]
    org: Option<String>,
    /// Organisational unit (OU)
    #[arg(long)]
    ou: Option<String>,
    /// Two-letter country code (C)
    #[arg(long)]
    country: Option<String>,
    /// E-mail address
    #[arg(long)]
    email: Option<String>,
    /// Validity in days
    #[arg(long, default_value_t = 1095)]
    days: u32,
    /// Key algorithm: rsa2048, rsa3072 or ecdsa-p256
    #[arg(long, default_value = "rsa2048")]
    algorithm: KeyAlgorithm,
    /// Output .p12 / .pfx path
    #[arg(short, long)]
    out: PathBuf,
    #[command(flatten)]
    password: PasswordArgs,
    /// Overwrite the output file if it exists
    #[arg(long)]
    force: bool,
}

#[derive(Args)]
struct SignArgs {
    /// PDF to sign
    input: PathBuf,
    /// Where to write the signed PDF
    #[arg(short, long)]
    out: PathBuf,
    /// Signing identity (.p12 / .pfx)
    #[arg(long, value_name = "FILE")]
    p12: PathBuf,
    #[command(flatten)]
    password: PasswordArgs,
    /// Page number for the visible signature (1-based)
    #[arg(long, default_value_t = 1)]
    page: u32,
    /// Visible box as x,y,width,height in PDF points (origin bottom-left)
    #[arg(long, value_name = "X,Y,W,H", conflicts_with = "invisible")]
    rect: Option<String>,
    /// Create an invisible signature
    #[arg(long)]
    invisible: bool,
    /// Reason for signing
    #[arg(long)]
    reason: Option<String>,
    /// Signing location
    #[arg(long)]
    location: Option<String>,
    /// Contact information (default: the e-mail and mobile number)
    #[arg(long)]
    contact: Option<String>,
    /// Name shown in the box when it differs from the certificate name
    #[arg(long)]
    name: Option<String>,
    /// E-mail address shown in the box
    #[arg(long)]
    email: Option<String>,
    /// Mobile number shown in the box
    #[arg(long)]
    mobile: Option<String>,
    /// Box design: standard, classic, minimal, stamp, logo-watermark or logo-side
    #[arg(long, default_value = "standard")]
    style: AppearancePreset,
    /// Logo image (PNG, JPEG or TIFF) for the logo styles
    #[arg(long, value_name = "IMAGE")]
    logo: Option<PathBuf>,
    /// Draw a frame around the box (Stamp always has its double border)
    #[arg(long)]
    border: bool,
    /// Text size as a percentage of the largest that fits the box (40-100)
    #[arg(long, value_name = "PERCENT", default_value_t = 100.0)]
    text_scale: f64,
    /// Largest size of the detail text, in points (4-72)
    #[arg(long, value_name = "PT", default_value_t = 36.0)]
    max_text_size: f64,
    /// Size of the name relative to the detail text (1.0-2.5)
    #[arg(long, value_name = "FACTOR", default_value_t = 1.5)]
    name_size: f64,
    /// Where the name goes: auto (left when it fits), left or top
    #[arg(long, value_name = "WHERE", default_value = "auto")]
    name_position: NamePosition,
    /// Opacity of the watermark logo, in percent (2-50)
    #[arg(long, value_name = "PERCENT", default_value_t = 6.0)]
    watermark_opacity: f64,
    /// Colour of the name, as RRGGBB (default: the style's own)
    #[arg(long, value_name = "RRGGBB", value_parser = parse_hex_color)]
    name_color: Option<[f64; 3]>,
    /// Colour of the details, as RRGGBB (default: the style's own)
    #[arg(long, value_name = "RRGGBB", value_parser = parse_hex_color)]
    text_color: Option<[f64; 3]>,
    /// Signature field name (default: next free SignatureN)
    #[arg(long)]
    field: Option<String>,
    /// Do not certify an unsigned document; add an approval signature instead
    #[arg(long)]
    no_certify: bool,
    /// When certifying, lock the document: no further changes or signatures (DocMDP P=1)
    #[arg(long, conflicts_with = "no_certify")]
    lock: bool,
    /// Show the date in the box in local time with UTC offset instead of UTC
    #[arg(long)]
    local_time: bool,
}

#[derive(Args)]
struct VerifyArgs {
    /// PDF to verify
    input: PathBuf,
    /// Trust anchor certificate (PEM or DER); repeatable
    #[arg(long, value_name = "CERT")]
    trust: Vec<PathBuf>,
    /// Print the report as JSON
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct PasswordArgs {
    /// Password for the .p12 file (prefer --password-file or the environment variable)
    #[arg(long, env = "PDF_SIGNER_PASSWORD", hide_env_values = true)]
    password: Option<String>,
    /// Read the password from the first line of a file
    #[arg(long, value_name = "FILE", conflicts_with = "password")]
    password_file: Option<PathBuf>,
}

impl PasswordArgs {
    fn resolve(&self, prompt: &str) -> Result<String> {
        if let Some(p) = &self.password {
            return Ok(p.clone());
        }
        if let Some(f) = &self.password_file {
            let s =
                std::fs::read_to_string(f).with_context(|| format!("reading {}", f.display()))?;
            return Ok(s.lines().next().unwrap_or_default().to_string());
        }
        rpassword::prompt_password(prompt).context("reading password from terminal")
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Keygen(a) => keygen(a).map(|_| ExitCode::SUCCESS),
        Command::Sign(a) => sign(*a).map(|_| ExitCode::SUCCESS),
        Command::Verify(a) => verify(a),
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn keygen(a: KeygenArgs) -> Result<()> {
    if a.out.exists() && !a.force {
        bail!(
            "{} already exists (use --force to overwrite)",
            a.out.display()
        );
    }
    let password = a.password.resolve("New .p12 password: ")?;
    if a.password.password.is_none() && a.password.password_file.is_none() {
        let again = rpassword::prompt_password("Repeat password: ")?;
        if again != password {
            bail!("passwords do not match");
        }
    }
    let opts = KeygenOptions {
        common_name: a.cn,
        organization: a.org,
        organizational_unit: a.ou,
        country: a.country,
        email: a.email,
        valid_days: a.days,
        algorithm: a.algorithm,
    };
    let p12 = generate_self_signed_p12(&opts, &password)?;
    std::fs::write(&a.out, p12).with_context(|| format!("writing {}", a.out.display()))?;
    let id = SigningIdentity::from_p12_file(&a.out, &password)?;
    println!(
        "Wrote {} ({}, CN={}, valid until {})",
        a.out.display(),
        a.algorithm.label(),
        id.common_name,
        id.not_after
    );
    Ok(())
}

fn parse_rect(s: &str) -> Result<SignatureRect> {
    let v: Vec<f64> = s
        .split(',')
        .map(|p| p.trim().parse::<f64>())
        .collect::<std::result::Result<_, _>>()
        .context("--rect must be four numbers: x,y,width,height")?;
    if v.len() != 4 {
        bail!("--rect must be four numbers: x,y,width,height");
    }
    Ok(SignatureRect {
        x: v[0],
        y: v[1],
        width: v[2],
        height: v[3],
    })
}

fn sign(a: SignArgs) -> Result<()> {
    if a.page == 0 {
        bail!("--page is 1-based");
    }
    let pdf = std::fs::read(&a.input).with_context(|| format!("reading {}", a.input.display()))?;
    let password = a.password.resolve("Password for .p12: ")?;
    let identity = SigningIdentity::from_p12_file(&a.p12, &password)?;
    let rect = if a.invisible {
        None
    } else {
        Some(match &a.rect {
            Some(r) => parse_rect(r)?,
            None => SignatureRect {
                x: 36.0,
                y: 36.0,
                width: 220.0,
                height: 64.0,
            },
        })
    };
    let req = SignRequest {
        page: a.page - 1,
        rect,
        reason: a.reason,
        location: a.location,
        contact_info: a.contact,
        name: a.name,
        email: a.email,
        mobile: a.mobile,
        preset: a.style,
        logo: match &a.logo {
            Some(p) => Some(
                LogoImage::from_file(p).with_context(|| format!("reading logo {}", p.display()))?,
            ),
            None => None,
        },
        appearance: AppearanceOptions {
            border: a.border,
            text_scale: a.text_scale / 100.0,
            max_text_size: a.max_text_size,
            name_scale: a.name_size,
            name_position: a.name_position,
            watermark_opacity: a.watermark_opacity / 100.0,
            name_color: a.name_color,
            text_color: a.text_color,
        },
        certify: if a.no_certify {
            CertifyMode::Never
        } else {
            CertifyMode::Auto
        },
        docmdp_permission: if a.lock { 1 } else { 2 },
        local_time: a.local_time,
        field_name: a.field,
        signing_time: None,
    };
    let out = sign_pdf(&pdf, &identity, &req)?;
    write_atomic(&a.out, &out.pdf)?;
    println!(
        "Signed {} as {} ({}) -> {}",
        a.input.display(),
        identity.common_name,
        if out.certified {
            "certification, DocMDP P=2"
        } else {
            "approval signature"
        },
        a.out.display()
    );
    Ok(())
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_extension("pdf.partial");
    std::fs::write(&tmp, data).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

#[derive(Serialize)]
struct JsonSig<'a> {
    field: &'a str,
    status: &'a str,
    signer: &'a str,
    subject: Option<&'a str>,
    signing_time: Option<&'a str>,
    reason: Option<&'a str>,
    location: Option<&'a str>,
    certification_p: Option<u8>,
    page: Option<u32>,
    rect: Option<[f64; 4]>,
    crypto_ok: bool,
    covers_whole_document: bool,
    trusted: bool,
    self_signed: bool,
    notes: &'a [String],
}

fn load_cert(path: &Path) -> Result<Vec<u8>> {
    let raw = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let text = String::from_utf8_lossy(&raw);
    if let Some(start) = text.find("-----BEGIN CERTIFICATE-----") {
        let body: String = text[start + 27..]
            .lines()
            .take_while(|l| !l.starts_with("-----END"))
            .collect();
        return base64_decode(body.trim())
            .with_context(|| format!("decoding PEM in {}", path.display()));
    }
    Ok(raw)
}

fn base64_decode(s: &str) -> Result<Vec<u8>> {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        let v = T.iter().position(|&t| t == c).context("invalid base64")? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

fn verify(a: VerifyArgs) -> Result<ExitCode> {
    let pdf = std::fs::read(&a.input).with_context(|| format!("reading {}", a.input.display()))?;
    let anchors = a
        .trust
        .iter()
        .map(|p| load_cert(p))
        .collect::<Result<Vec<_>>>()?;
    let report = verify_pdf_with_trust(&pdf, &anchors)?;

    if a.json {
        let sigs: Vec<JsonSig> = report
            .signatures
            .iter()
            .map(|s| JsonSig {
                field: &s.field_name,
                status: s.status.label(),
                signer: &s.signer_cn,
                subject: s.signer_subject.as_deref(),
                signing_time: s.signing_time.as_deref(),
                reason: s.reason.as_deref(),
                location: s.location.as_deref(),
                certification_p: s.certification,
                page: s.page.map(|p| p + 1),
                rect: s.rect,
                crypto_ok: s.crypto_ok,
                covers_whole_document: s.covers_whole_document,
                trusted: s.trusted,
                self_signed: s.self_signed,
                notes: &s.notes,
            })
            .collect();
        let doc = serde_json::json!({
            "file": a.input.display().to_string(),
            "all_valid": report.all_valid(),
            "docmdp_permission": report.docmdp_permission,
            "unsigned_changes_after_last_signature": report.unsigned_changes_after_last_signature,
            "signatures": sigs,
        });
        println!("{}", serde_json::to_string_pretty(&doc)?);
    } else if report.signatures.is_empty() {
        println!("{}: no signatures found", a.input.display());
    } else {
        println!(
            "{}: {} signature(s)",
            a.input.display(),
            report.signatures.len()
        );
        if let Some(p) = report.docmdp_permission {
            println!(
                "Certified document, DocMDP P={p} ({})",
                signer_core::verify::docmdp_label(p)
            );
        }
        for (i, s) in report.signatures.iter().enumerate() {
            println!();
            println!(
                "[{}] {}  {}",
                i + 1,
                s.status.label().to_uppercase(),
                s.field_name
            );
            println!("    Signer:   {}", s.signer_cn);
            if let Some(t) = &s.signing_time {
                println!("    Time:     {t}");
            }
            if let Some(r) = &s.reason {
                println!("    Reason:   {r}");
            }
            if let Some(l) = &s.location {
                println!("    Location: {l}");
            }
            match (s.page, s.rect) {
                (Some(p), Some(r)) => println!(
                    "    Widget:   page {} at [{:.1} {:.1} {:.1} {:.1}]",
                    p + 1,
                    r[0],
                    r[1],
                    r[2],
                    r[3]
                ),
                _ => println!("    Widget:   invisible"),
            }
            for n in &s.notes {
                println!("    - {n}");
            }
        }
        if report.unsigned_changes_after_last_signature {
            println!("\nWarning: the file contains unsigned changes after the last signature.");
        }
    }

    let ok = report.all_valid();
    let any_bad = report
        .signatures
        .iter()
        .any(|s| s.status != SignatureStatus::Valid);
    Ok(if ok && !any_bad {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}
