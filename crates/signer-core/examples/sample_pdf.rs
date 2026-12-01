//! Generate a two-page sample agreement for trying out the signer.
//!
//! ```sh
//! cargo run -p signer-core --example sample_pdf -- samples/agreement.pdf
//! ```

use lopdf::{dictionary, Document, Object, Stream};
use signer_core::appearance::text_width;

const PAGE_W: f64 = 595.0; // A4
const PAGE_H: f64 = 842.0;
const LEFT: f64 = 64.0;
const RIGHT: f64 = PAGE_W - 64.0;

struct Writer {
    pages: Vec<String>,
    cur: String,
    y: f64,
    /// (title, page index, y) of each heading, for the document outline.
    headings: Vec<(String, usize, f64)>,
}

impl Writer {
    fn new() -> Self {
        Self {
            pages: Vec::new(),
            cur: String::new(),
            y: PAGE_H - 72.0,
            headings: Vec::new(),
        }
    }

    fn ensure(&mut self, h: f64) {
        if self.y - h < 80.0 {
            self.finish_page();
        }
    }

    fn finish_page(&mut self) {
        let n = self.pages.len() + 1;
        self.cur.push_str(&format!(
            "0.55 0.58 0.64 rg BT /F1 8.5 Tf {LEFT} 40 Td (Northwind Analytics GmbH  -  Master Services Agreement MSA-2026-0418) Tj ET\n\
             BT /F1 8.5 Tf {} 40 Td (Page {n}) Tj ET\n",
            RIGHT - 30.0
        ));
        self.pages.push(std::mem::take(&mut self.cur));
        self.y = PAGE_H - 72.0;
    }

    fn text(&mut self, font: &str, size: f64, x: f64, color: &str, s: &str) {
        self.cur.push_str(&format!(
            "{color} rg BT /{font} {size} Tf {x:.2} {:.2} Td ({}) Tj ET\n",
            self.y,
            esc(s)
        ));
    }

    fn title(&mut self, s: &str, sub: &str) {
        self.text("F2", 22.0, LEFT, "0.10 0.165 0.34", s);
        self.y -= 20.0;
        self.text("F1", 10.0, LEFT, "0.42 0.45 0.50", sub);
        self.y -= 14.0;
        self.rule(0.10, 0.165, 0.34, 1.5);
        self.y -= 22.0;
    }

    fn rule(&mut self, r: f64, g: f64, b: f64, w: f64) {
        self.cur.push_str(&format!(
            "{r} {g} {b} RG {w} w {LEFT} {:.2} m {RIGHT} {:.2} l S\n",
            self.y, self.y
        ));
    }

    fn heading(&mut self, s: &str) {
        self.ensure(40.0);
        self.y -= 8.0;
        self.headings
            .push((s.to_string(), self.pages.len(), self.y + 16.0));
        self.text("F2", 12.0, LEFT, "0.10 0.165 0.34", s);
        self.y -= 6.0;
        self.rule(0.87, 0.89, 0.93, 0.6);
        self.y -= 16.0;
    }

    fn para(&mut self, s: &str) {
        let size = 10.5;
        let max = (RIGHT - LEFT) / size;
        let mut line = String::new();
        for word in s.split_whitespace() {
            let cand = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if text_width(&cand, false) > max && !line.is_empty() {
                self.ensure(15.0);
                self.text("F1", size, LEFT, "0.11 0.14 0.20", &line);
                self.y -= 15.0;
                line = word.to_string();
            } else {
                line = cand;
            }
        }
        if !line.is_empty() {
            self.ensure(15.0);
            self.text("F1", size, LEFT, "0.11 0.14 0.20", &line);
            self.y -= 15.0;
        }
        self.y -= 6.0;
    }

    fn table(&mut self, rows: &[[&str; 3]]) {
        let cols = [LEFT, LEFT + 220.0, LEFT + 340.0, RIGHT];
        let row_h = 20.0;
        self.ensure(row_h * rows.len() as f64 + 10.0);
        for (i, row) in rows.iter().enumerate() {
            let top = self.y + 14.0;
            if i == 0 {
                self.cur.push_str(&format!(
                    "0.95 0.96 0.98 rg {LEFT} {:.2} {} {row_h} re f\n",
                    top - row_h,
                    RIGHT - LEFT
                ));
            }
            self.cur.push_str(&format!(
                "0.87 0.89 0.93 RG 0.6 w {LEFT} {:.2} {} {row_h} re S\n",
                top - row_h,
                RIGHT - LEFT
            ));
            for (c, cell) in row.iter().enumerate() {
                let font = if i == 0 { "F2" } else { "F1" };
                self.text(font, 10.0, cols[c] + 8.0, "0.11 0.14 0.20", cell);
            }
            self.y -= row_h;
        }
        self.y -= 14.0;
    }

    fn signature_lines(&mut self) {
        self.ensure(120.0);
        self.y -= 70.0;
        for (x, who) in [(LEFT, "For the Provider"), (LEFT + 250.0, "For the Client")] {
            self.cur.push_str(&format!(
                "0.55 0.58 0.64 RG 0.6 w {x} {:.2} m {:.2} {:.2} l S\n",
                self.y,
                x + 210.0,
                self.y
            ));
            self.cur.push_str(&format!(
                "0.42 0.45 0.50 rg BT /F1 9 Tf {x} {:.2} Td ({who}) Tj ET\n",
                self.y - 13.0
            ));
        }
        self.y -= 30.0;
    }
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
}

fn main() {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "agreement.pdf".into());
    let mut w = Writer::new();
    w.title(
        "Master Services Agreement",
        "Agreement No. MSA-2026-0418   |   Effective 1 December 2026",
    );
    w.para("This Master Services Agreement (the \"Agreement\") is entered into by and between Northwind Analytics GmbH, Friedrichstrasse 120, 10117 Berlin, Germany (the \"Provider\"), and Contoso Retail Ltd., 25 Harbour Road, London, United Kingdom (the \"Client\").");
    w.heading("1. Services");
    w.para("The Provider shall deliver the data platform services described in each Statement of Work (\"SOW\") agreed in writing by the parties. Each SOW forms part of this Agreement and sets out deliverables, milestones and acceptance criteria. In the event of a conflict, this Agreement prevails over any SOW unless the SOW expressly states otherwise.");
    w.heading("2. Term and Termination");
    w.para("This Agreement commences on the Effective Date and continues for twenty-four (24) months. Either party may terminate this Agreement for material breach by giving thirty (30) days' written notice, provided the breach has not been cured within that period.");
    w.heading("3. Fees and Payment");
    w.table(&[
        ["Item", "Amount", "Due"],
        ["Platform onboarding", "EUR 18,000", "On signature"],
        ["Monthly subscription", "EUR 4,250", "Monthly in advance"],
        [
            "Professional services",
            "EUR 1,200 per day",
            "Monthly in arrears",
        ],
    ]);
    w.para("Invoices are payable within thirty (30) days of receipt. Late payments accrue interest at the statutory rate. All fees are exclusive of value added tax, which the Client shall pay at the applicable rate.");
    w.heading("4. Confidentiality");
    w.para("Each party shall keep the other party's Confidential Information secret and use it solely for the purpose of performing this Agreement. These obligations survive termination of this Agreement for a period of five (5) years.");
    w.heading("5. Data Protection");
    w.para("The Provider processes personal data only on documented instructions from the Client and in accordance with the Data Processing Addendum attached as Annex B, including the technical and organisational measures described therein.");
    w.heading("6. Limitation of Liability");
    w.para("Except for breaches of confidentiality and liability that cannot be limited by law, each party's aggregate liability under this Agreement is limited to the fees paid or payable in the twelve (12) months preceding the event giving rise to the claim.");
    w.heading("7. Governing Law");
    w.para("This Agreement is governed by the laws of the Federal Republic of Germany. The courts of Berlin shall have exclusive jurisdiction over any dispute arising out of or in connection with this Agreement.");
    w.heading("8. Signatures");
    w.para("By signing below, each party confirms that it has read and agrees to the terms of this Agreement. The parties sign with certificate-based digital signatures; the first signature certifies the document so that its content can no longer be changed without invalidating the signatures.");
    w.signature_lines();
    w.finish_page();

    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let f1 = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
    let f2 = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica-Bold", "Encoding" => "WinAnsiEncoding" });
    let res = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => f1, "F2" => f2 } });
    let mut kids = Vec::new();
    for content in &w.pages {
        let mut stream = Stream::new(dictionary! {}, content.clone().into_bytes());
        let _ = stream.compress();
        let cid = doc.add_object(stream);
        let pid = doc
            .add_object(dictionary! { "Type" => "Page", "Parent" => pages_id, "Contents" => cid });
        kids.push(Object::Reference(pid));
    }
    let count = kids.len() as i64;
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => kids.clone(), "Count" => count, "Resources" => res,
            "MediaBox" => vec![0.into(), 0.into(), Object::Real(PAGE_W as f32), Object::Real(PAGE_H as f32)],
        }),
    );
    let info = doc.add_object(dictionary! {
        "Title" => Object::string_literal("Master Services Agreement"),
        "Producer" => Object::string_literal("pdf-signer sample generator"),
    });
    // Document outline (bookmarks): one entry per heading.
    let outlines_id = doc.new_object_id();
    let item_ids: Vec<lopdf::ObjectId> = w.headings.iter().map(|_| doc.new_object_id()).collect();
    for (i, (title, page, y)) in w.headings.iter().enumerate() {
        let mut item = dictionary! {
            "Title" => Object::string_literal(title.as_str()),
            "Parent" => outlines_id,
            "Dest" => vec![kids[*page].clone(), "XYZ".into(), Object::Integer(0), Object::Real(*y as f32), Object::Null],
        };
        if i > 0 {
            item.set("Prev", item_ids[i - 1]);
        }
        if i + 1 < item_ids.len() {
            item.set("Next", item_ids[i + 1]);
        }
        doc.objects.insert(item_ids[i], Object::Dictionary(item));
    }
    doc.objects.insert(
        outlines_id,
        Object::Dictionary(dictionary! {
            "Type" => "Outlines",
            "First" => *item_ids.first().expect("headings"),
            "Last" => *item_ids.last().expect("headings"),
            "Count" => item_ids.len() as i64,
        }),
    );
    let catalog = doc.add_object(dictionary! {
        "Type" => "Catalog", "Pages" => pages_id, "Outlines" => outlines_id, "PageMode" => "UseOutlines",
    });
    doc.trailer.set("Root", catalog);
    doc.trailer.set("Info", info);
    doc.save(&out).expect("write PDF");
    println!("Wrote {out} ({count} pages)");
}
