<p align="center">
  <img src="assets/icon.png" width="112" alt="PDF Signer logo">
</p>

<h1 align="center">PDF Signer</h1>

<p align="center">
  A PDF reader for macOS and Windows that can sign documents with a certificate<br>
  and check existing signatures. Written in Rust.
</p>

> **Note:** This project was built mostly with AI, and its signing and verification code hasn't been
> independently reviewed. Don't rely on it alone for important or legal documents.

![A signed agreement with the signature panel open](docs/screenshots/signature-panel-dark.png)

## What it does

- **Read:** tabs, thumbnails, bookmarks, search, text selection and a night mode.
- **Edit:** rotate, reorder, insert, extract and delete pages, or add text.
- **Sign:** draw a box and sign with a `.p12` or `.pfx` file. You can create a test one in the app.
- **Verify:** see who signed, whether the signature is valid, and which pages changed afterwards.

Editing a signed PDF removes its signatures, so edit first and sign last. More pictures are in [docs/screenshots](docs/screenshots).

## Install

Download it from the [latest release](https://github.com/Chetan-boi/pdf-signer/releases/latest) and unzip it. The apps aren't code-signed, so your system will warn you the first time:

- **macOS:** run `xattr -dr com.apple.quarantine "PDF Signer.app"`, then open it.
- **Windows:** choose *More info*, then *Run anyway*. Keep `pdfium.dll` next to the `.exe`.

To try it out, open the signed and tampered PDFs in [samples](samples).

## Command line

```sh
pdf-signer keygen --cn "Your Name" -o me.p12
pdf-signer sign in.pdf -o signed.pdf --p12 me.p12
pdf-signer verify signed.pdf
```

Add `--help` to any command for its options.

## Build it yourself

You need [rustup](https://rustup.rs). It installs the right Rust version from `rust-toolchain.toml`.

```sh
scripts/fetch-pdfium.sh            # downloads the PDF renderer
cargo run --release -p signer-gui  # starts the app
cargo test --workspace             # runs the tests
```

On Windows, run `.\package.ps1` instead of the first line. `package.sh` and `package.ps1` build the release downloads.

## Limitations

- No trusted timestamps or embedded revocation data (signatures are PAdES B-B).
- Can't sign encrypted PDFs, print, annotate or fill in forms.
- Test certificates are self-signed, so other PDF apps won't trust them.
- The *Detect* button for location asks [ipapi.co](https://ipapi.co) for your approximate city. Nothing is sent unless you click it.

## License

[MIT](LICENSE). Releases include [PDFium](https://pdfium.googlesource.com/pdfium/), which has its own licenses, included in each download. Signature checks use [underskrift](https://crates.io/crates/underskrift).
