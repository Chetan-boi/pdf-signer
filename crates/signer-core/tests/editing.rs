//! Page operations and text boxes.

mod common;

use common::*;
use signer_core::*;

fn rotations(pdf: &[u8]) -> Vec<i64> {
    page_geometries(pdf)
        .unwrap()
        .iter()
        .map(|g| g.rotate)
        .collect()
}

fn edit(pdf: &[u8], e: Edit) -> Vec<u8> {
    edit_pdf(pdf, &e).unwrap().pdf
}

/// All page content of the document, concatenated in page order.
fn content(pdf: &[u8]) -> Vec<String> {
    let doc = lopdf::Document::load_mem(pdf).unwrap();
    doc.get_pages()
        .values()
        .map(|id| String::from_utf8_lossy(&doc.get_page_content(*id).unwrap()).into_owned())
        .collect()
}

#[test]
fn rotate_turns_one_page_a_quarter() {
    let pdf = sample_pdf(false);
    let once = edit(
        &pdf,
        Edit::RotatePage {
            page: 1,
            clockwise: true,
        },
    );
    assert_eq!(rotations(&once), vec![0, 90]);
    let back = edit(
        &once,
        Edit::RotatePage {
            page: 1,
            clockwise: false,
        },
    );
    assert_eq!(rotations(&back), vec![0, 0]);
    let left = edit(
        &pdf,
        Edit::RotatePage {
            page: 0,
            clockwise: false,
        },
    );
    assert_eq!(rotations(&left), vec![270, 0]);
}

#[test]
fn delete_move_and_insert_change_the_page_order() {
    for modern in [false, true] {
        let pdf = sample_pdf(modern);
        let texts = content(&pdf);
        assert!(texts[0].contains("Page 1 of 2") && texts[1].contains("Page 2 of 2"));

        let moved = edit(&pdf, Edit::MovePage { from: 1, to: 0 });
        let texts = content(&moved);
        assert!(texts[0].contains("Page 2 of 2") && texts[1].contains("Page 1 of 2"));
        // The pages keep the size they inherited from the old page tree.
        assert_eq!(page_geometries(&moved).unwrap()[0].media_box[2], 612.0);

        let deleted = edit_pdf(&pdf, &Edit::DeletePage { page: 0 }).unwrap();
        assert_eq!(deleted.pages, 1);
        assert!(content(&deleted.pdf)[0].contains("Page 2 of 2"));
        assert!(matches!(
            edit_pdf(&deleted.pdf, &Edit::DeletePage { page: 0 }),
            Err(SignerError::Edit(_))
        ));

        let blank = edit_pdf(&pdf, &Edit::InsertBlankPage { at: 1 }).unwrap();
        assert_eq!(blank.pages, 3);
        let texts = content(&blank.pdf);
        assert!(texts[1].trim().is_empty() && texts[2].contains("Page 2 of 2"));

        let merged = edit_pdf(
            &pdf,
            &Edit::InsertPdf {
                at: 2,
                pdf: deleted.pdf.clone(),
            },
        )
        .unwrap();
        assert_eq!(merged.pages, 3);
        let texts = content(&merged.pdf);
        assert!(texts[2].contains("Page 2 of 2"));
        assert_eq!(page_geometries(&merged.pdf).unwrap().len(), 3);
    }
}

#[test]
fn out_of_range_pages_are_rejected() {
    let pdf = sample_pdf(false);
    for e in [
        Edit::DeletePage { page: 2 },
        Edit::MovePage { from: 0, to: 2 },
        Edit::InsertBlankPage { at: 3 },
        Edit::RotatePage {
            page: 9,
            clockwise: true,
        },
    ] {
        assert!(
            matches!(edit_pdf(&pdf, &e), Err(SignerError::PageOutOfRange { .. })),
            "{e:?}"
        );
    }
}

#[test]
fn add_text_writes_escaped_lines_on_the_page() {
    let pdf = sample_pdf(false);
    let out = edit(
        &pdf,
        Edit::AddText(TextBox {
            page: 1,
            x: 100.0,
            y: 500.0,
            size: 14.0,
            color: [0.8, 0.0, 0.0],
            text: "Reviewed (final)\nsecond line".into(),
        }),
    );
    let texts = content(&out);
    assert!(!texts[0].contains("Reviewed"));
    let page = &texts[1];
    assert!(page.contains("Page 2 of 2"), "the old content is kept");
    assert!(page.contains("(Reviewed \\(final\\)) Tj"));
    assert!(page.contains("(second line) Tj"));
    assert!(page.contains("1 0 0 1 100 500 cm"));
    // On a rotated page the text is turned to stay upright for the reader.
    let rotated = edit(
        &pdf,
        Edit::RotatePage {
            page: 0,
            clockwise: true,
        },
    );
    let out = edit(
        &rotated,
        Edit::AddText(TextBox {
            page: 0,
            x: 50.0,
            y: 60.0,
            size: 10.0,
            color: [0.0; 3],
            text: "Note".into(),
        }),
    );
    assert!(content(&out)[0].contains("0 1 -1 0 50 60 cm"));
    // The page still has its original font next to the new one.
    assert!(matches!(
        edit_pdf(
            &pdf,
            &Edit::AddText(TextBox {
                page: 0,
                x: 0.0,
                y: 0.0,
                size: 10.0,
                color: [0.0; 3],
                text: "  ".into(),
            })
        ),
        Err(SignerError::Edit(_))
    ));
}

#[test]
fn editing_a_signed_document_removes_its_signatures() {
    let pdf = sample_pdf(false);
    let (_, alice) = identity("Alice Example", KeyAlgorithm::EcdsaP256, "pw");
    let req = SignRequest {
        page: 0,
        rect: Some(SignatureRect {
            x: 72.0,
            y: 80.0,
            width: 240.0,
            height: 70.0,
        }),
        ..Default::default()
    };
    let signed = sign_pdf(&pdf, &alice, &req).unwrap().pdf;
    assert_eq!(verify_pdf(&signed).unwrap().signatures.len(), 1);

    let out = edit_pdf(
        &signed,
        &Edit::RotatePage {
            page: 1,
            clockwise: true,
        },
    )
    .unwrap();
    assert_eq!(out.removed_signatures, 1);
    let report = verify_pdf(&out.pdf).unwrap();
    assert!(report.signatures.is_empty(), "no broken signature is left");
    // The result is an ordinary unsigned document: it can be signed again.
    let again = sign_pdf(&out.pdf, &alice, &req).unwrap();
    assert!(again.certified);
    assert!(verify_pdf(&again.pdf).unwrap().all_valid());
}

#[test]
fn extract_keeps_the_chosen_pages_in_order() {
    let pdf = sample_pdf(false);
    let one = extract_pages(&pdf, &[1]).unwrap();
    let texts = content(&one);
    assert_eq!(texts.len(), 1);
    assert!(texts[0].contains("Page 2 of 2"));
    let swapped = extract_pages(&pdf, &[1, 0]).unwrap();
    assert!(content(&swapped)[0].contains("Page 2 of 2"));
    assert!(matches!(
        extract_pages(&pdf, &[5]),
        Err(SignerError::PageOutOfRange { .. })
    ));
}
