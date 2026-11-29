//! Simulate an attacker editing a signed PDF by appending an unsigned
//! incremental update that replaces text on page 1. The original signed
//! bytes stay untouched, so every signature is still cryptographically
//! intact, yet the verifier reports the document as tampered because the
//! page content differs from what was signed.
//!
//! ```sh
//! cargo run -p signer-core --example tamper_demo -- signed.pdf tampered.pdf "EUR 18,000" "EUR 81,000"
//! ```

use std::io::Write;

use lopdf::{Document, Object, Stream};
use signer_core::incremental::{last_startxref, serialize};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 5 {
        eprintln!("usage: tamper_demo <signed.pdf> <out.pdf> <find> <replace>");
        std::process::exit(2);
    }
    let signed = std::fs::read(&args[1]).expect("read input");
    let doc = Document::load_mem(&signed).expect("parse PDF");

    // Find the first page content stream containing the text.
    let mut target = None;
    for page_id in doc.get_pages().values() {
        for cid in doc.get_page_contents(*page_id) {
            if let Ok(Object::Stream(s)) = doc.get_object(cid) {
                let data = s
                    .decompressed_content()
                    .unwrap_or_else(|_| s.content.clone());
                if data.windows(args[3].len()).any(|w| w == args[3].as_bytes()) {
                    target = Some((cid, data));
                    break;
                }
            }
        }
        if target.is_some() {
            break;
        }
    }
    let (cid, data) = target.expect("text not found in any content stream");
    let replaced = String::from_utf8_lossy(&data)
        .replacen(&args[3], &args[4], 1)
        .into_bytes();

    let mut out = signed.clone();
    if out.last() != Some(&b'\n') {
        out.push(b'\n');
    }
    let off = out.len();
    writeln!(out, "{} {} obj", cid.0, cid.1).unwrap();
    serialize(
        &mut out,
        &Object::Stream(Stream::new(lopdf::Dictionary::new(), replaced)),
    );
    out.extend_from_slice(b"\nendobj\n");
    let xref = out.len();
    let prev = last_startxref(&signed).expect("startxref");
    let size = doc
        .trailer
        .get(b"Size")
        .and_then(Object::as_i64)
        .expect("Size");
    let root = doc
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .expect("Root");
    write!(
        out,
        "xref\n{} 1\n{:010} {:05} n\r\ntrailer\n<</Size {size}/Root {} {} R/Prev {prev}>>\nstartxref\n{xref}\n%%EOF\n",
        cid.0, off, cid.1, root.0, root.1
    )
    .unwrap();
    std::fs::write(&args[2], out).expect("write output");
    println!(
        "Replaced \"{}\" with \"{}\" in an unsigned revision -> {}",
        args[3], args[4], args[2]
    );
}
