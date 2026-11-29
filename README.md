<p align="center">
  <img src="assets/icon.png" width="112" alt="PDF Signer icon">
</p>

<h1 align="center">PDF Signer</h1>

<p align="center">
  Certificate-based digital signatures for PDF documents, following PAdES (ETSI EN 319 142) and ISO 32000-1.<br>
  A cross-platform desktop application and command-line tool for macOS and Windows, written entirely in Rust.
</p>

<p align="center">
  <a href="https://github.com/Chetan-boi/pdf-signer/actions/workflows/ci.yml"><img src="https://github.com/Chetan-boi/pdf-signer/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/Chetan-boi/pdf-signer/releases/latest"><img src="https://img.shields.io/github/v/release/Chetan-boi/pdf-signer" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT License"></a>
</p>

<p align="center">
  <img src="docs/screenshots/signatures-valid.png" alt="A certified and counter-signed agreement with both signatures verified" width="900">
</p>

PDF Signer applies the same kind of signature that Adobe Acrobat calls a *certificate signature*: a
cryptographic CMS signature bound to an X.509 certificate, embedded in the PDF and visible on the page.
It is not a drawn or scanned signature. Every signature is appended as an incremental update, so signing
never rewrites earlier content and never breaks the signatures that are already there.

## Contents

- [Features](#features)
- [Screenshots](#screenshots)
- [Download](#download)
- [Using the desktop app](#using-the-desktop-app)
- [Signature styles and logos](#signature-styles-and-logos)
- [Command-line tool](#command-line-tool)
- [How signing works](#how-signing-works)
- [Verification](#verification)
- [Interoperability testing](#interoperability-testing)
- [Building from source](#building-from-source)
- [Packaging](#packaging)
- [Using the library](#using-the-library)
- [Project layout](#project-layout)
- [Limitations](#limitations)
- [Acknowledgements](#acknowledgements)
- [License](#license)

## Features

- **PAdES baseline signatures** (`ETSI.CAdES.detached`, SHA-256) with RSA 2048/3072 or ECDSA P-256/P-384 keys
  from `.p12` / `.pfx` files.
- **Certification on first signature.** The first signer certifies the document with DocMDP `P = 2`: page
  content is locked, while form filling and further signatures remain allowed.
- **Counter-signing.** Later signers append approval signatures. Earlier revisions, the DocMDP dictionary and
  the original AcroForm are never modified in place.
- **Strictly incremental.** New objects and a new cross-reference section are appended after the last
  `%%EOF`. Classic xref tables and cross-reference streams are both supported, and the original style is kept.
- **Vector signature appearance** at any position, showing `Digitally signed by <CN>`, an ISO-8601 UTC
  timestamp with milliseconds, and optional name, e-mail, mobile, reason and location fields. Text is sized
  to fit the box exactly and stays upright on rotated pages.
- **Five appearance styles**: Classic, Minimal, Stamp, Logo watermark and Logo side. The styles contain no
  personal data; the logo styles use any PNG, JPEG or TIFF logo, with white backgrounds made transparent
  automatically. Organisation logos can be provided through a local `branding` folder.
- **Verification** of every signature: ByteRange digest, CMS signature, ESS signing certificate, and a
  comparison of each signed revision with the final file to detect content changed after signing.
- **Desktop application** (egui + PDFium): HiDPI page rendering, drag-to-place signature boxes with a live
  preview, a signature panel with Valid / Tampered status, and a built-in test certificate generator.
- **Command-line tool** with `keygen`, `sign` and `verify` (plain text or JSON output).
- **Self-signed certificate generation** with the key usages Acrobat expects of a signing certificate.
- **Clear error handling.** Wrong certificate passwords, encrypted or restricted PDFs and a missing PDFium
  library are reported in dialogs instead of crashing.

## Screenshots

**Placing a signature.** Drag a rectangle on any page; the box shows a live preview of the final appearance
and the sidebar reports the exact position in PDF points.

<img src="docs/screenshots/place-signature.png" alt="Placing a signature box on page 2" width="900">

**Choosing a style.** Five appearance styles, with a live preview on the page. The logo styles use an
organisation logo; here the fictional Northwind logo from `samples/`.

<img src="docs/screenshots/appearance-presets.png" alt="Appearance styles and logo selection" width="900">

**Tampering is detected.** Here the fee on page 1 was changed after both parties signed. The signed bytes are
still intact, but the content no longer matches what was signed, so both signatures are reported as
tampered.

<img src="docs/screenshots/tampered.png" alt="Both signatures reported as tampered after an edit" width="900">

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/generate-certificate.png" alt="Generate Test Certificate dialog"></td>
    <td width="50%"><img src="docs/screenshots/error-bad-password.png" alt="Incorrect password dialog"></td>
  </tr>
  <tr>
    <td align="center">Generating a self-signed test certificate</td>
    <td align="center">A wrong certificate password</td>
  </tr>
</table>

## Download

Prebuilt packages are attached to each [release](https://github.com/Chetan-boi/pdf-signer/releases/latest).

| Platform | File | Contents |
| --- | --- | --- |
| macOS 11+ (Apple Silicon and Intel) | `PDF-Signer-<version>-macos-universal.zip` | `PDF Signer.app` with PDFium inside the bundle |
| macOS 11+ | `pdf-signer-cli-<version>-macos-universal.tar.gz` | Command-line tool |
| Windows 10/11 (x64) | `PDF-Signer-<version>-windows-x64.zip` | `PDF Signer.exe`, `pdf-signer.exe` and `pdfium.dll` |

The packages are not signed with an Apple Developer ID or a Windows code-signing certificate:

- **macOS:** after unzipping, right-click `PDF Signer.app` and choose *Open* the first time, or run
  `xattr -dr com.apple.quarantine "PDF Signer.app"`.
- **Windows:** if SmartScreen appears, choose *More info*, then *Run anyway*. Keep `pdfium.dll` in the same
  folder as the executables.

## Using the desktop app

1. **Open a PDF** with *Open PDF...*, Ctrl/Cmd+O, or by dropping the file onto the window. The
   *Signatures* panel immediately lists any existing signatures with signer, time and status.
2. **Choose a certificate.** Click *Load .p12 / .pfx...* and enter its password, or click
   *Generate Test Cert...* to create a self-signed certificate. The generated file is saved and loaded
   automatically.
3. **Fill in the details** you want in the box: name, e-mail, mobile, reason and location. All are optional;
   empty fields are left out. The app remembers them (never the password) for next time.
4. **Choose a style** under *Appearance*. For the logo styles, pick a logo from the list or click
   *Choose image...*.
5. **Place the signature.** Drag a rectangle on any page. A single click drops a default-sized box. Tick
   *Invisible signature* to sign without a box.
6. **Click *Sign & Save PDF*** and choose where to save. The signed file is written next to the original by
   default and reopened at once, so the new signature appears in the panel with its verification result.

The sidebar states what the next signature will be: the first signature certifies the document, later ones
are approval signatures. Click a signature card to see its details and jump to its page; signature boxes on
the page are outlined in green (valid) or red (tampered).

Keyboard shortcuts: Ctrl/Cmd+O open, Ctrl/Cmd + and Ctrl/Cmd - zoom, Ctrl/Cmd+0 fit width.

## Command-line tool

```text
pdf-signer keygen  --cn <NAME> [--org ..] [--country ..] [--email ..] [--algorithm rsa2048|rsa3072|ecdsa-p256] -o <FILE.p12>
pdf-signer sign    <IN.pdf> -o <OUT.pdf> --p12 <FILE.p12> [--page N] [--rect X,Y,W,H | --invisible]
                   [--style classic|minimal|stamp|logo-watermark|logo-side] [--logo IMAGE]
                   [--name ..] [--email ..] [--mobile ..] [--reason ..] [--location ..]
pdf-signer verify  <FILE.pdf> [--trust CERT.pem]... [--json]
```

Passwords can be given with `--password`, `--password-file`, the `PDF_SIGNER_PASSWORD` environment
variable, or typed at the prompt. Coordinates are PDF points with the origin at the bottom-left of the page.

```sh
# Create two identities
pdf-signer keygen --cn "Anna Weber" --org "Northwind Analytics GmbH" --country DE -o anna.p12
pdf-signer keygen --cn "James Carter" --algorithm ecdsa-p256 -o james.p12

# Anna certifies the document with her company logo, James counter-signs on page 2
pdf-signer sign agreement.pdf -o signed.pdf --p12 anna.p12 --page 2 --rect 64,540,250,86 \
    --style logo-side --logo northwind-logo.png --email anna.weber@example.com \
    --reason "Approved on behalf of Northwind" --location "Berlin, Germany"
pdf-signer sign signed.pdf -o countersigned.pdf --p12 james.p12 --page 2 --rect 322,540,210,86 \
    --style stamp --email james.carter@example.com \
    --reason "Accepted by Contoso" --location "London, United Kingdom"

pdf-signer verify countersigned.pdf
```

```text
countersigned.pdf: 2 signature(s)
Certified document, DocMDP P=2 (form filling and signing allowed)

[1] VALID  Signature1
    Signer:   Anna Weber
    Time:     2026-11-29T07:43:08Z
    Reason:   Approved on behalf of Northwind
    Location: Berlin, Germany
    Widget:   page 2 at [64.0 540.0 314.0 626.0]
    - Signed content is intact; later revisions only add signatures or form data.
    - Certification signature (DocMDP P=2: form filling and signing allowed).
    - Self-signed certificate: the signer's identity has not been verified by a certificate authority.

[2] VALID  Signature2
    Signer:   James Carter
    ...
```

`verify` exits with status 0 when every signature is valid, 1 when any signature is invalid or tampered,
and 2 on errors. Use `--json` for machine-readable output and `--trust` to mark certificates as trusted
anchors.

## Signature styles and logos

| Style | Description |
| --- | --- |
| Classic | Light panel with an accent bar on the left. |
| Minimal | White panel with a hairline border. |
| Stamp | Centred text inside a rounded double border. |
| Logo watermark | The logo, faded to 16 % opacity, behind the text. |
| Logo side | The logo in a column on the left, a divider, and the text on the right. |

Every style shows the same information: `Digitally signed by <CN>`, then any of *Name* (when it differs
from the certificate name), *Email*, *Mobile*, the *Date* with milliseconds (for example
`2026-11-29T07:43:08.480Z`), *Reason* and *Location*. E-mail and mobile number are also written to the
signature's `/ContactInfo` entry. The styles themselves carry no personal information.

**Logos.** Logos are embedded as image XObjects with a soft mask, so transparency is preserved. When an
image has no alpha channel, near-white pixels are made transparent, colours along anti-aliased edges are
restored, and empty borders are trimmed. Images larger than 900 pixels are downscaled.

**The `branding` folder.** Logos placed in a `branding` folder appear in the app's *Logo* list, named after
the file (`Acme-Corp.png` becomes "Acme Corp"). The app looks next to the executable, in the macOS bundle's
`Contents/Resources/branding`, and in the working directory. The repository's `branding/` folder is ignored
by git, and the packaging scripts copy its images into the package. This gives an internal build with
company logos preinstalled, while the public source and release builds contain none.

## How signing works

Each signature is one incremental update appended to the file:

```text
%PDF-1.7 ... original document ... %%EOF                    <- never modified
N 0 obj <</Type/Sig/SubFilter/ETSI.CAdES.detached
         /ByteRange [0 a b c] /Contents <CMS ...> /M (D:...)
         /Reason (...) /Location (...) /Reference [DocMDP]>>  <- certification only
   widget annotation + signature field (/FT /Sig), appearance XObject, fonts
   new revision of the AcroForm (field appended, SigFlags 3)
   new revision of the page /Annots
   new revision of the catalog (/Perms /DocMDP)              <- certification only
xref / xref stream, trailer /Prev -> previous section, %%EOF
```

- **ByteRange** covers the whole file except the `/Contents` hex string. The SHA-256 digest of those bytes is
  signed into a CAdES-detached CMS structure with the `signingCertificateV2` attribute, as PAdES requires.
- **Certification.** When the document has no signature yet, the signature dictionary gets a
  `/Reference` entry with `/TransformMethod /DocMDP` and `/TransformParams << /P 2 /V /1.2 >>`, and the
  catalog points to it from `/Perms /DocMDP`. Signing an already certified document adds an approval
  signature instead; a document certified with `P = 1` is refused.
- **Approval signatures** append new revisions of the AcroForm and the page's annotation list. The
  certification signature dictionary is not touched, and the original objects remain byte-for-byte in place.
- **Appearance.** The widget's normal appearance is a Form XObject drawn with vector operators and the
  standard Helvetica fonts, plus an image XObject with a soft mask for the logo styles. The desktop app's
  preview is painted from the same list of shapes, so it matches the signed output.

## Verification

Verification combines two layers:

1. **Cryptographic checks** (through [`underskrift`](https://crates.io/crates/underskrift)): the ByteRange
   layout, the message digest over the signed bytes, the CMS signature, and the ESS signing certificate
   reference.
2. **Revision comparison.** For every signature, the revision it signed is reopened and the content of each
   page (content streams, resources, fonts and images, but not annotations or form fields) is compared with
   the final file. A signature is reported as **Tampered** if its bytes were altered *or* if page content was
   changed in a later, unsigned revision. For certified documents, comments added after a `P = 2`
   certification are also reported.

Statuses:

| Status | Meaning |
| --- | --- |
| Valid | The signature verifies and the signed content is unchanged. |
| Tampered | The signed bytes were modified, or the page content changed after signing. |
| Invalid | The signature cannot be verified (malformed or unsupported). |

Trust is reported separately. Self-signed certificates verify cryptographically but are flagged as not
issued by a certificate authority. Pass `--trust` on the command line to treat specific certificates as
trusted.

## Interoperability testing

Signed files were checked with independent tools during development:

| Tool | Result |
| --- | --- |
| Poppler `pdfsig` (NSS) | Both signatures of a certified, counter-signed document: *Signature is Valid*. After flipping a byte in the original content: *Digest Mismatch* for both. |
| `qpdf --check` | No syntax or stream errors, for files with classic xref tables and with cross-reference streams. |
| pyHanko 0.38 with Acrobat-equivalent change rules | Certification level `FILL_FORMS` (P=2), `docmdp_ok = True`, intact and valid for both signers. |

Two notes on other validators:

- pyHanko's *default* policy rejects new visible signature fields after a certification signature. Its
  documentation states that this is stricter than Acrobat, which allows them; with
  `allow_new_visible_after_certify=True` the files pass.
- `pdfsig` checks the signed byte ranges only, so for a document edited in an unsigned incremental update it
  still prints *Signature is Valid* with *Not total document signed*. PDF Signer compares the page content
  as well and reports such a document as tampered.

The structures written (PAdES CMS, DocMDP transform parameters, incremental AcroForm revisions) follow those
Adobe Acrobat produces. When opening a document in Acrobat, a self-signed certificate shows as
*validity unknown* until it is added to the trusted certificates.

## Building from source

Requirements: a current stable Rust toolchain (1.95 or newer, required by egui 0.37; developed with 1.97). The GUI loads PDFium at runtime; the build itself needs no C
toolchain beyond what Rust uses by default.

```sh
git clone https://github.com/Chetan-boi/pdf-signer.git
cd pdf-signer

cargo test --workspace                 # unit and integration tests
cargo build --release                  # CLI and GUI

scripts/fetch-pdfium.sh                # downloads PDFium for the host into libs/<platform>/
cargo run --release -p signer-gui      # start the desktop app
cargo run --release -p signer-cli -- --help
```

On Windows, run `.\package.ps1` once (it downloads `pdfium.dll` into `libs\windows-x64\`), or download it
from [bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases) yourself.

The desktop app looks for PDFium in this order: the `PDFIUM_DYNAMIC_LIB_PATH` environment variable (a file
or a directory), the executable's directory, `../Frameworks` inside a macOS app bundle, `libs/<platform>/`
in the working directory, and finally the system library path. If none is found, the app opens with a
*Locate PDFium...* button.

The repository also contains two examples:

```sh
cargo run -p signer-core --example sample_pdf -- samples/agreement.pdf          # the sample document
cargo run -p signer-core --example tamper_demo -- signed.pdf tampered.pdf "EUR 18,000" "EUR 81,000"
```

## Packaging

| Script | Platform | Result |
| --- | --- | --- |
| `./package.sh` | macOS | `dist/PDF Signer.app` with `libpdfium.dylib` in `Contents/Frameworks`, ad-hoc signed, plus zip archives. `--universal` builds a single arm64 + x86_64 bundle. |
| `.\package.ps1` | Windows | `dist\PDF-Signer-<version>-windows-x64\` containing `PDF Signer.exe`, `pdf-signer.exe` and `pdfium.dll` side by side, plus a zip. |

Both scripts also copy any logos from `branding/` into the package (see
[Signature styles and logos](#signature-styles-and-logos)).

Both scripts download the pinned PDFium build (`chromium/8125`, matching `pdfium-render`'s API) if it is not
already in `libs/`. Publishing a GitHub release runs the same scripts in
[`.github/workflows/release.yml`](.github/workflows/release.yml) and attaches the archives.

## Using the library

`signer-core` has no GUI dependencies and can be used on its own:

```rust
use signer_core::{
    sign_pdf, verify_pdf, AppearancePreset, LogoImage, SignRequest, SignatureRect, SigningIdentity,
};

let identity = SigningIdentity::from_p12_file("anna.p12", "password")?;
let pdf = std::fs::read("agreement.pdf")?;

let signed = sign_pdf(&pdf, &identity, &SignRequest {
    page: 1, // zero-based
    rect: Some(SignatureRect { x: 64.0, y: 560.0, width: 210.0, height: 66.0 }),
    reason: Some("Approved".into()),
    location: Some("Berlin".into()),
    email: Some("anna.weber@example.com".into()),
    preset: AppearancePreset::LogoSide,
    logo: Some(LogoImage::from_file("logo.png")?),
    ..Default::default()
})?;
assert!(signed.certified);
std::fs::write("agreement-signed.pdf", &signed.pdf)?;

let report = verify_pdf(&signed.pdf)?;
assert!(report.all_valid());
```

## Project layout

```text
crates/
  signer-core/   signing, verification, key generation, appearance streams (no GUI dependencies)
    src/incremental.rs   byte-exact incremental writer and PDF serialiser
    src/sign.rs          certification and approval signatures
    src/verify.rs        verification and revision comparison
    src/appearance.rs    vector appearance stream and text layout
    src/keygen.rs        self-signed PKCS#12 generation
    tests/signing.rs     end-to-end tests
  signer-cli/    pdf-signer command-line tool
  signer-gui/    desktop application (eframe/egui, pdfium-render, rfd)
scripts/fetch-pdfium.sh  PDFium download helper
package.sh, package.ps1  macOS and Windows packaging
assets/                  application icon
branding/                local organisation logos (ignored by git)
samples/                 sample agreement and the fictional Northwind demo logo
```

The integration tests cover the three core guarantees (a certification signature with DocMDP `P = 2`
verifies; a counter-signature with a second certificate verifies for both signers; flipping one byte of the
original content stream fails both signatures) plus cross-reference streams, invisible signatures, content
changed in an unsigned revision, every appearance style with and without logos, millisecond timestamps,
wrong passwords and invalid placements.

## Limitations

- Signatures are PAdES baseline B-B. Trusted timestamps (B-T) and embedded revocation data (B-LT/B-LTA) are
  not added yet.
- Encrypted PDFs cannot be signed. Remove the security settings first.
- The test certificates are self-signed and are meant for evaluation. For legally meaningful signatures,
  use a certificate issued by a certificate authority.
- `underskrift`'s software signer hashes the digest a second time for ECDSA keys, which produces signatures
  that other verifiers reject. PDF Signer uses its own ECDSA signer that signs the digest as a prehash; RSA
  keys use `underskrift` directly.

## Acknowledgements

- [underskrift](https://crates.io/crates/underskrift) for CMS construction and signature verification
- [lopdf](https://crates.io/crates/lopdf) for PDF parsing
- [PDFium](https://pdfium.googlesource.com/pdfium/) via [pdfium-render](https://crates.io/crates/pdfium-render),
  with prebuilt binaries from [bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries)
- [egui / eframe](https://github.com/emilk/egui) and [rfd](https://crates.io/crates/rfd) for the desktop app
- [rcgen](https://crates.io/crates/rcgen), [p12](https://crates.io/crates/p12) and the RustCrypto crates for
  key and certificate handling

## License

PDF Signer is released under the [MIT License](LICENSE). PDFium, which is distributed alongside the
application binaries, is licensed under the BSD 3-Clause license and includes third-party components under
their own licenses. All of these license texts are included in each package (`Contents/Resources/ThirdPartyLicenses`
in the macOS bundle, `licenses\pdfium` in the Windows folder).
