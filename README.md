<p align="center">
  <img src="assets/icon.png" width="112" alt="PDF Signer icon">
</p>

<h1 align="center">PDF Signer</h1>

<p align="center">
  A fast, native PDF reader for macOS and Windows with certificate-based digital signatures at its core.<br>
  PAdES (ETSI EN 319 142) and ISO 32000-1 signing, written entirely in Rust.
</p>

<p align="center">
  <a href="https://github.com/Chetan-boi/pdf-signer/actions/workflows/ci.yml"><img src="https://github.com/Chetan-boi/pdf-signer/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/Chetan-boi/pdf-signer/releases/latest"><img src="https://img.shields.io/github/v/release/Chetan-boi/pdf-signer" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT License"></a>
</p>

<p align="center">
  <img src="docs/screenshots/signature-panel.png" alt="A certified and counter-signed agreement with the signature panel open" width="920">
</p>

PDF Signer opens, searches and reads PDF documents like a desktop reader should, with tabs, thumbnails,
bookmarks, text selection and fast HiDPI rendering, and handles the everyday edits: rotating, reordering,
inserting and deleting pages, and adding text. Its signature tools work the way Adobe Acrobat's
certificate signatures do: drag a box, choose a digital ID, and the signature is appended as an incremental
update. Nothing is rewritten, so earlier signatures stay valid. Opening a signed document shows at once who
signed it, whether it was certified, and whether anything changed afterwards, down to the page.

> **Note:** This project was built mostly with AI, and its signing and verification code hasn't been
> independently reviewed. Don't rely on it alone for important or legal documents.

## Contents

- [Highlights](#highlights)
- [Download](#download)
- [Reading documents](#reading-documents)
- [Editing documents](#editing-documents)
- [Signing documents](#signing-documents)
- [Verifying signatures](#verifying-signatures)
- [Signature appearance](#signature-appearance)
- [Command-line tool](#command-line-tool)
- [How signing works](#how-signing-works)
- [Interoperability testing](#interoperability-testing)
- [Building from source](#building-from-source)
- [Packaging](#packaging)
- [Using the library](#using-the-library)
- [Project layout](#project-layout)
- [Limitations](#limitations)
- [Acknowledgements](#acknowledgements)
- [License](#license)

## Highlights

**Reader**

- Tabs for several documents, a Home view with recent files, and reopening at the page you left off.
- Page thumbnails, document bookmarks (outline), page navigation, zoom presets, fit width and fit page,
  Ctrl/Cmd + scroll and pinch zoom, a hand tool.
- Find in document with highlighted results, text selection with copy, and select all on a page.
- Light and dark themes, and a night reading mode that darkens pages while keeping their colours.
- Document properties, export of the current page as PNG and of the full text.

**Editing**

- Page tools in the thumbnails pane: rotate, move up and down, insert a blank page or the pages of another
  PDF, extract a page, delete.
- An *Add text* tool: click a page, type, pick a size and a colour.
- Undo, and a Save that never overwrites the original by accident.

**Signing**

- An Acrobat-style workflow: *Sign with certificate*, drag a signature field, then sign in the
  *Sign with a Digital ID* dialog with a live preview of the appearance.
- PAdES baseline signatures (`ETSI.CAdES.detached`, SHA-256) with RSA 2048/3072 or ECDSA P-256/P-384 digital
  IDs from `.p12` / `.pfx` files. Test IDs can be created in the app.
- The first signature certifies the document with DocMDP `P = 2`, or locks it completely (`P = 1`). Later
  signatures are approval signatures appended as new revisions.
- Six appearance styles, including Acrobat's *Standard* look and two styles with an organisation logo. Name,
  e-mail, mobile, reason and location fields, a timestamp with milliseconds in UTC or local time, and a
  *Detect* button for the location.
- A **Settings** tab for the look of new signatures: border, text size, name size and position, watermark
  opacity and colours, with a live preview.

**Verification**

- An Acrobat-style message bar and signature panel with Valid / Tampered status for every signature.
- A **tamper locator**: pages changed after signing are outlined in the document and marked on their
  thumbnails, and each signature lists the affected pages.
- **View signed version** opens any signature's revision exactly as it was signed, in a read-only tab.
- Certificate details (subject, issuer, validity, key, algorithm, fingerprint) with certificate export, and
  an HTML verification report.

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

The `samples` folder of this repository contains an unsigned agreement, a certified and counter-signed copy,
and a tampered copy to try the verification features with.

## Reading documents

<img src="docs/screenshots/home.png" alt="Home view with tools and recent files" width="920">

The Home view offers the main tools and lists recently opened files with the page you were reading. Open
files with *Open a file*, Ctrl/Cmd+O, or by dropping them onto the window; each document opens in its own tab.

<img src="docs/screenshots/reader.png" alt="Reading with thumbnails, search results and a text selection" width="920">

The toolbar provides the select and hand tools, page navigation, zoom and search. The navigation pane on
the left switches between page thumbnails, bookmarks and the signature panel. Search results are
highlighted in the page, with the current one in orange; Enter and Shift+Enter move between them. Drag with
the select tool to select text, double-click to select a word, and copy with Ctrl/Cmd+C or the context
menu.

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/dark-theme.png" alt="Dark theme with the bookmarks pane"></td>
    <td width="50%"><img src="docs/screenshots/night-mode.png" alt="Night reading mode"></td>
  </tr>
  <tr>
    <td align="center">Dark theme with the document outline</td>
    <td align="center">Night reading mode</td>
  </tr>
</table>

| Shortcut | Action |
| --- | --- |
| Ctrl/Cmd+O, Ctrl/Cmd+W, Ctrl+Tab | Open, close tab, next tab |
| Ctrl/Cmd+F | Find in document |
| Ctrl/Cmd + / - , Ctrl/Cmd+0, 1, 2 | Zoom in / out, fit width, actual size, fit page |
| PageDown / PageUp, Home / End | Next / previous page, first / last page |
| Ctrl/Cmd+A, Ctrl/Cmd+C | Select all text on the page, copy |
| Ctrl/Cmd+Shift+S | Sign with certificate |
| Ctrl/Cmd+D | Document properties |

## Editing documents

<img src="docs/screenshots/editing.png" alt="Page tools in the thumbnails pane and text added to a page" width="920">

Open the **Page thumbnails** pane. The tools above the thumbnails act on the current page, and every
thumbnail has the same commands in its context menu (they are also in *Edit > Page*):

| Command | What it does |
| --- | --- |
| Rotate Left / Right | Turns the page a quarter. |
| Move Up / Down | Changes the page order. |
| Insert Blank Page After | Adds an empty page of the same size. |
| Insert Pages from PDF After... | Inserts every page of another PDF. |
| Extract Page... | Saves the page as a PDF of its own. |
| Delete Page | Removes the page (a document keeps at least one). |

**Add text.** Choose the *Add text* tool in the toolbar (or *Edit > Add Text...*), click where the text should
start, type it, and pick a size and colour. Text uses Helvetica, so it is limited to Latin-1 characters, and
stays upright on rotated pages.

<img src="docs/screenshots/add-text.png" alt="The Add text dialog" width="920">

**Saving.** Edits apply to the open document only; a dot in the tab marks unsaved edits.
<kbd>Ctrl/Cmd</kbd>+<kbd>Z</kbd> undoes the last edit (up to 20). <kbd>Ctrl/Cmd</kbd>+<kbd>S</kbd> saves: the
first time it asks for a file name and suggests `<name>-edited.pdf`, so the original stays as it was unless
you choose to replace it. Closing a tab or the window with unsaved edits asks first.

**Signed documents.** An edit rewrites the file, which would break every signature in it. PDF Signer asks
before editing a signed document and then removes the signatures from the edited copy, rather than leaving
signatures that no longer verify. Edit first, sign last. Views of an earlier signed version are read-only.

## Signing documents

1. Click **Sign with certificate**. A banner asks you to drag a rectangle where the signature should appear;
   a single click places a default-sized field.
2. The **Sign with a Digital ID** dialog opens. Choose a digital ID (add a `.p12` / `.pfx` file, or
   *Create test ID* for a self-signed one) and enter its password. Unlocked IDs stay unlocked for the
   session; passwords are never stored.
3. Choose an appearance and fill in the details to show. The preview uses the proportions of the field you
   drew. *Detect* fills in the location, and *Lock document after signing* certifies with "no changes
   allowed" when the document has no signature yet.
4. Click **Sign** and choose where to save. The signed file opens in the same tab with the new signature
   selected in the signature panel.

<img src="docs/screenshots/sign-dialog.png" alt="The Sign with a Digital ID dialog with the Standard appearance" width="920">

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/place-signature.png" alt="Placing a signature field"></td>
    <td width="50%"><img src="docs/screenshots/sign-dialog-logo.png" alt="Signing with a logo style and local time"></td>
  </tr>
  <tr>
    <td align="center">Placing the signature field</td>
    <td align="center">Logo style, mobile number and local time</td>
  </tr>
</table>

Sign *Invisibly* (Sign menu) adds a signature without a visible field. Details you enter (name, e-mail,
mobile, reason, location, style, logo) are remembered between launches; the digital ID list remembers the
files and the names of their certificates.

**Location detection.** The *Detect* button looks up the approximate city of your internet connection with
[ipapi.co](https://ipapi.co) and falls back to the city of the computer's time zone when there is no network.
Nothing is sent unless you click the button.

## Verifying signatures

<img src="docs/screenshots/tampered.png" alt="A tampered document: the message bar, the signature panel and the changed page" width="920">

Every document is verified when it opens. The message bar under the toolbar summarises the result in the way
Acrobat does ("Certified by Anna Weber. Signed and all signatures are valid.", or a red warning). The
signature panel lists the signatures in revision order; expand one to see why it is valid or not, the pages
changed after it was applied, its reason, location and field, and buttons for the certificate and the signed
version.

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/signed-version.png" alt="Viewing the signed version of a revision"></td>
    <td width="50%"><img src="docs/screenshots/certificate.png" alt="Signature properties with certificate details"></td>
  </tr>
  <tr>
    <td align="center">View signed version: the document exactly as signed</td>
    <td align="center">Certificate details</td>
  </tr>
</table>

Verification combines two layers:

1. **Cryptographic checks** (through [`underskrift`](https://crates.io/crates/underskrift)): the ByteRange
   layout, the message digest over the signed bytes, the CMS signature, and the ESS signing certificate
   reference.
2. **Revision comparison.** For every signature, the revision it signed is reopened and the content of each
   page (content streams, resources, fonts and images, but not annotations or form fields) is compared with
   the final file. A signature is reported as **Tampered** if its bytes were altered *or* if page content was
   changed in a later, unsigned revision; the changed pages are reported individually. For certified
   documents, comments added after a `P = 2` certification and any change after a `P = 1` certification are
   reported too.

| Status | Meaning |
| --- | --- |
| Valid | The signature verifies and the signed content is unchanged. |
| Tampered | The signed bytes were modified, or the page content changed after signing. |
| Invalid | The signature cannot be verified (malformed, unsupported, or a substituted certificate). |

Trust is reported separately. Self-signed certificates verify cryptographically but are flagged as not
issued by a certificate authority. *Sign > Export Verification Report* saves a self-contained HTML report.

## Signature appearance

<img src="docs/screenshots/signature-styles.png" alt="The six signature styles, signed and verified in the reader" width="920">

| Style | Description |
| --- | --- |
| Standard (default) | Acrobat's look: the name large on the left, the details on the right. Stacked in narrow fields. |
| Classic | Light panel with an accent bar on the left. |
| Minimal | Just the text, drawn directly on the page. |
| Stamp | Centred text inside a rounded double border. |
| Logo watermark | The logo, faint (6 % opacity), behind the details. |
| Logo side | The logo in a column on the left, a divider, and the text on the right; in square and tall boxes the logo sits above the text. |

Apart from Standard, the styles share one text block: `Digitally signed by` as a small caption, the name as
a bold headline, and the details in two aligned columns. The name sits to the **left** of the details, with a
divider between them, and the text is sized to fill the field. Only a field too narrow to read that way puts
the name on top. In the watermark style the logo always sits behind the details, to the right of the divider.

None of the styles draws a border unless you ask for one (Stamp keeps its double border), and the reader
shows signatures exactly as signed: a status outline appears only while a signature is hovered or selected.

**Settings.** The **Settings** tab (next to Home, or <kbd>Ctrl/Cmd</kbd>+<kbd>,</kbd>) holds the defaults for
new signatures, with a live preview in a wide, medium or square field:

| Setting | Meaning | Default |
| --- | --- | --- |
| Border | Draw a frame around the signature | off |
| Text size | Percentage of the largest text that fits the field | 100 % |
| Largest text | Upper limit for the detail text | 36 pt |
| Name size | Size of the name relative to the details | 1.5 x |
| Name position | Left when it fits, always left, or always on top | left when it fits |
| Watermark opacity | Opacity of the logo in the watermark style | 6 % |
| Name colour, text colour | Custom colours instead of the style's own | style's own |

The same tab holds the signer details (name, e-mail, mobile, location, reason, local time) and the reading
preferences (dark theme, night mode, navigation pane).

<img src="docs/screenshots/settings.png" alt="The Settings tab with the signature appearance options and a live preview" width="920">

Every style shows `Digitally signed by <CN>`, then any of *Name* (when it differs from the certificate
name), *Email*, *Mobile*, the *Date* with milliseconds (`2026-12-01T17:01:30.032Z`, or with the local UTC
offset such as `2026-12-01T22:31:02.359+05:30`), *Reason* and *Location*. E-mail and mobile number are also
written to the signature's `/ContactInfo` entry. The styles themselves carry no personal information.

**Logos.** Logos (PNG, JPEG or TIFF) are embedded as image XObjects with a soft mask, so transparency is
preserved. When an image has no alpha channel, near-white pixels are made transparent, colours along
anti-aliased edges are restored, and empty borders are trimmed.

**The `branding` folder.** Logos placed in a `branding` folder appear in the app's logo list, named after the
file (`Acme-Corp.png` becomes "Acme Corp"). The app looks next to the executable, in the macOS bundle's
`Contents/Resources/branding`, and in the working directory. The repository's `branding/` folder is ignored
by git and the packaging scripts copy its images into the package, so an internal build can ship with company
logos while the public source and releases contain none.

## Command-line tool

```text
pdf-signer keygen  --cn <NAME> [--org ..] [--country ..] [--email ..] [--algorithm rsa2048|rsa3072|ecdsa-p256] -o <FILE.p12>
pdf-signer sign    <IN.pdf> -o <OUT.pdf> --p12 <FILE.p12> [--page N] [--rect X,Y,W,H | --invisible]
                   [--style standard|classic|minimal|stamp|logo-watermark|logo-side] [--logo IMAGE]
                   [--name ..] [--email ..] [--mobile ..] [--reason ..] [--location ..]
                   [--border] [--text-scale PERCENT] [--max-text-size PT] [--name-size FACTOR]
                   [--name-position auto|left|top] [--watermark-opacity PERCENT]
                   [--name-color RRGGBB] [--text-color RRGGBB]
                   [--lock] [--local-time] [--no-certify]
pdf-signer verify  <FILE.pdf> [--trust CERT.pem]... [--json]
```

Passwords can be given with `--password`, `--password-file`, the `PDF_SIGNER_PASSWORD` environment
variable, or typed at the prompt. Coordinates are PDF points with the origin at the bottom-left of the page.

```sh
pdf-signer keygen --cn "Anna Weber" --org "Northwind Analytics GmbH" --country DE -o anna.p12
pdf-signer keygen --cn "James Carter" --algorithm ecdsa-p256 -o james.p12

# Anna certifies the agreement, James counter-signs on page 2
pdf-signer sign agreement.pdf -o signed.pdf --p12 anna.p12 --page 2 --rect 64,562,236,60 \
    --email anna.weber@example.com --reason "Approved on behalf of Northwind" --location "Berlin, Germany"
pdf-signer sign signed.pdf -o countersigned.pdf --p12 james.p12 --page 2 --rect 314,562,236,60 \
    --reason "Accepted by Contoso" --location "London, United Kingdom"

pdf-signer verify countersigned.pdf
```

```text
countersigned.pdf: 2 signature(s)
Certified document, DocMDP P=2 (form filling and signing allowed)

[1] VALID  Signature1
    Signer:   Anna Weber
    Time:     2026-12-01T17:01:30Z
    Reason:   Approved on behalf of Northwind
    Location: Berlin, Germany
    Widget:   page 2 at [64.0 562.0 300.0 622.0]
    - Signed content is intact; later revisions only add signatures or form data.
    - Certification signature (DocMDP P=2: form filling and signing allowed).
    - Self-signed certificate: the signer's identity has not been verified by a certificate authority.

[2] VALID  Signature2
    Signer:   James Carter
    ...
```

`verify` exits with status 0 when every signature is valid, 1 when any signature is invalid or tampered,
and 2 on errors. Use `--json` for machine-readable output and `--trust` to mark certificates as trusted.

## How signing works

Each signature is one incremental update appended to the file:

```text
%PDF-1.7 ... original document ... %%EOF                    <- never modified
N 0 obj <</Type/Sig/SubFilter/ETSI.CAdES.detached
         /ByteRange [0 a b c] /Contents <CMS ...> /M (D:...)
         /Reason (...) /Location (...) /Reference [DocMDP]>>  <- certification only
   widget annotation + signature field (/FT /Sig), appearance XObject, fonts, logo image
   new revision of the AcroForm (field appended, SigFlags 3)
   new revision of the page /Annots
   new revision of the catalog (/Perms /DocMDP)              <- certification only
xref / xref stream, trailer /Prev -> previous section, %%EOF
```

- **ByteRange** covers the whole file except the `/Contents` hex string. The SHA-256 digest of those bytes is
  signed into a CAdES-detached CMS structure with the `signingCertificateV2` attribute, as PAdES requires.
- **Certification.** When the document has no signature yet, the signature dictionary gets a `/Reference`
  entry with `/TransformMethod /DocMDP` and `/TransformParams << /P 2 /V /1.2 >>` (or `/P 1` when locking),
  and the catalog points to it from `/Perms /DocMDP`. Signing an already certified document adds an approval
  signature instead; a document certified with `P = 1` is refused.
- **Approval signatures** append new revisions of the AcroForm and the page's annotation list. The
  certification signature dictionary is not touched, and the original objects remain byte-for-byte in place.
- **Appearance.** The widget's normal appearance is a Form XObject drawn with vector operators and the
  standard Helvetica fonts, plus an image XObject with a soft mask for the logo styles. On pages with
  `/Rotate`, the appearance is counter-rotated so it reads upright. The app's previews are painted from the
  same list of shapes, so they match the signed output.

## Interoperability testing

Signed files were checked with independent tools during development:

| Tool | Result |
| --- | --- |
| Poppler `pdfsig` (NSS) | Every signature of certified, counter-signed and locked documents in all styles: *Signature is Valid*. After flipping a byte in the original content: *Digest Mismatch* for all signatures. |
| `qpdf --check` | No syntax or stream errors, for files with classic xref tables and with cross-reference streams. |
| pyHanko 0.38 with Acrobat-equivalent change rules | Certification level `FILL_FORMS` (P=2), `docmdp_ok = True`, intact and valid for every signer, including logo styles. |

Two notes on other validators:

- pyHanko's *default* policy rejects new visible signature fields after a certification signature. Its
  documentation states that this is stricter than Acrobat, which allows them; with
  `allow_new_visible_after_certify=True` the files pass.
- `pdfsig` checks the signed byte ranges only, so for a document edited in an unsigned incremental update it
  still prints *Signature is Valid* with *Not total document signed*. PDF Signer compares the page content
  as well and reports such a document as tampered.

The structures written (PAdES CMS, DocMDP transform parameters, incremental AcroForm revisions) follow those
Adobe Acrobat produces. In Acrobat, a self-signed certificate shows as *validity unknown* until it is added to
the trusted certificates.

## Building from source

Requirements: a current stable Rust toolchain (1.95 or newer, required by egui 0.37; developed with 1.97).
The app loads PDFium at runtime; the build itself needs no C toolchain beyond what Rust uses by default.

```sh
git clone https://github.com/Chetan-boi/pdf-signer.git
cd pdf-signer

cargo test --workspace                 # unit and integration tests
cargo build --release                  # CLI and desktop app

scripts/fetch-pdfium.sh                # downloads PDFium for the host into libs/<platform>/
cargo run --release -p signer-gui      # start the desktop app
cargo run --release -p signer-cli -- --help
```

On Windows, run `.\package.ps1` once (it downloads `pdfium.dll` into `libs\windows-x64\`), or download it
from [bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases) yourself.

The app looks for PDFium in this order: the `PDFIUM_DYNAMIC_LIB_PATH` environment variable (a file or a
directory), the executable's directory, `../Frameworks` inside a macOS app bundle, `libs/<platform>/` in the
working directory, and the system library path. If none is found, it explains this and offers
*File > Locate PDFium*.

Other tools in the repository:

```sh
cargo run -p signer-core --example sample_pdf -- samples/agreement.pdf          # the sample agreement
cargo run -p signer-core --example tamper_demo -- signed.pdf tampered.pdf "EUR 18,000" "EUR 81,000"

# Render the real app offscreen (egui_kittest + wgpu) for screenshots; see crates/signer-gui/src/scenario.rs
SCN_OUT=home.png SCN_HOME=1 cargo run -p signer-gui --features screenshots --bin pdf-signer-shots
```

## Packaging

| Script | Platform | Result |
| --- | --- | --- |
| `./package.sh` | macOS | `dist/PDF Signer.app` with `libpdfium.dylib` in `Contents/Frameworks`, ad-hoc signed, plus zip archives. `--universal` builds a single arm64 + x86_64 bundle. |
| `.\package.ps1` | Windows | `dist\PDF-Signer-<version>-windows-x64\` containing `PDF Signer.exe`, `pdf-signer.exe` and `pdfium.dll` side by side, plus a zip. |

Both scripts download the pinned PDFium build (`chromium/8125`, matching `pdfium-render`'s API) if it is not
already in `libs/`, and copy any logos from `branding/` into the package. Publishing a GitHub release runs
the same scripts in [`.github/workflows/release.yml`](.github/workflows/release.yml) and attaches the archives.

## Using the library

`signer-core` has no GUI dependencies and can be used on its own:

```rust
use signer_core::{
    edit_pdf, sign_pdf, verify_pdf, AppearanceOptions, AppearancePreset, Edit, SignRequest, SignatureRect,
    SigningIdentity,
};

let identity = SigningIdentity::from_p12_file("anna.p12", "password")?;
let pdf = std::fs::read("agreement.pdf")?;

let signed = sign_pdf(&pdf, &identity, &SignRequest {
    page: 1, // zero-based
    rect: Some(SignatureRect { x: 64.0, y: 562.0, width: 236.0, height: 60.0 }),
    reason: Some("Approved".into()),
    location: Some("Berlin".into()),
    email: Some("anna.weber@example.com".into()),
    preset: AppearancePreset::Minimal,
    appearance: AppearanceOptions { name_scale: 1.8, ..Default::default() },
    local_time: true,
    ..Default::default()
})?;
assert!(signed.certified);
std::fs::write("agreement-signed.pdf", &signed.pdf)?;

let report = verify_pdf(&signed.pdf)?;
assert!(report.all_valid());

// Page edits rewrite the file and drop its signatures: edit first, sign last.
let rotated = edit_pdf(&pdf, &Edit::RotatePage { page: 0, clockwise: true })?;
assert_eq!(rotated.removed_signatures, 0);
```

## Project layout

```text
crates/
  signer-core/   signing, verification, key generation, appearances (no GUI dependencies)
    src/incremental.rs   byte-exact incremental writer and PDF serialiser
    src/sign.rs          certification and approval signatures
    src/verify.rs        verification, revision comparison, certificate details
    src/appearance.rs    appearance styles, options, logos and text layout
    src/edit.rs          page operations and text boxes
    src/keygen.rs        self-signed PKCS#12 generation
    tests/signing.rs     end-to-end signing tests
    tests/editing.rs     page editing tests
  signer-cli/    pdf-signer command-line tool
  signer-gui/    desktop reader (eframe/egui, pdfium-render, rfd)
    src/app.rs           menus, tabs, toolbar, message bar
    src/viewer.rs        page canvas: rendering, search, selection, placement
    src/navpane.rs       thumbnails, bookmarks, signature panel
    src/sign_dialog.rs   Sign with a Digital ID dialog
    src/home.rs          Home view
    src/settings_view.rs Settings tab
    src/editing.rs       page tools, Add text, undo and save
    src/document.rs      PDFium document, text, outline and texture caches
scripts/fetch-pdfium.sh  PDFium download helper
package.sh, package.ps1  macOS and Windows packaging
assets/                  application icon
branding/                local organisation logos (ignored by git)
samples/                 sample agreement, signed and tampered copies, demo logo
```

The integration tests cover the core guarantees (a certification signature with DocMDP `P = 2` verifies; a
counter-signature with a second certificate verifies for both signers; flipping one byte of the original
content stream fails both signatures) plus locking with `P = 1`, cross-reference streams, invisible
signatures, content changed in an unsigned revision with per-page reporting, certificate details, every
appearance style with and without logos, millisecond timestamps, wrong passwords and invalid placements.

## Limitations

- Signatures are PAdES baseline B-B. Trusted timestamps (B-T) and embedded revocation data (B-LT/B-LTA) are
  not added yet.
- Encrypted PDFs can be read when they have no open password, but not signed. Remove the security settings
  first.
- Editing is deliberately basic: page operations and added text. Existing text and images cannot be
  changed, added text is limited to Latin-1 (Helvetica), and an edit removes the document's signatures.
- Printing, annotations and form filling are not implemented yet; use *File > Save a Copy* and print from
  another application.
- Text selection works within one page at a time.
- The test digital IDs are self-signed and meant for evaluation. For legally meaningful signatures, use a
  certificate issued by a certificate authority.
- `underskrift`'s software signer hashes the digest a second time for ECDSA keys, which produces signatures
  that other verifiers reject. PDF Signer uses its own ECDSA signer that signs the digest as a prehash; RSA
  keys use `underskrift` directly.

## Acknowledgements

- [underskrift](https://crates.io/crates/underskrift) for CMS construction and signature verification
- [lopdf](https://crates.io/crates/lopdf) for PDF parsing
- [PDFium](https://pdfium.googlesource.com/pdfium/) via [pdfium-render](https://crates.io/crates/pdfium-render),
  with prebuilt binaries from [bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries)
- [egui / eframe](https://github.com/emilk/egui), [egui_kittest](https://crates.io/crates/egui_kittest) and
  [rfd](https://crates.io/crates/rfd) for the desktop app
- [Material Symbols](https://fonts.google.com/icons) via [egui_material_icons](https://crates.io/crates/egui_material_icons)
- [rcgen](https://crates.io/crates/rcgen), [p12](https://crates.io/crates/p12) and the RustCrypto crates for
  key and certificate handling

## License

PDF Signer is released under the [MIT License](LICENSE). PDFium, which is distributed alongside the
application binaries, is licensed under the BSD 3-Clause license and includes third-party components under
their own licenses. All of these license texts are included in each package (`Contents/Resources/ThirdPartyLicenses`
in the macOS bundle, `licenses\pdfium` in the Windows folder).
