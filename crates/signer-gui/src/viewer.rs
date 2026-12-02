//! Document tabs: view state and the page canvas.

use egui::{
    vec2, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, StrokeKind,
    Ui,
};
use egui_material_icons::icons;
use signer_core::{appearance, SignatureInfo};

use crate::document::Document;
use crate::theme;

pub const ZOOM_STEPS: [f32; 15] = [
    0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0,
];
const PAGE_GAP: f32 = 16.0;
const PAGE_MARGIN: f32 = 24.0;
/// Pages rasterised per frame at most, so scrolling stays responsive.
const RENDER_BUDGET: usize = 2;
/// Pages scanned per frame while searching.
const SEARCH_BUDGET: usize = 6;
pub const MIN_BOX: (f64, f64) = (40.0, 18.0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Select,
    Hand,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fit {
    Width,
    Page,
    Custom,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Nav {
    Pages,
    Bookmarks,
    Signatures,
}

/// A visible signature box, `[llx, lly, urx, ury]` in PDF user space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub page: usize,
    pub rect: [f64; 4],
}

#[derive(Clone, Copy)]
struct Drag {
    page: usize,
    start: (f64, f64),
    current: (f64, f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Selection {
    pub page: usize,
    pub anchor: usize,
    pub head: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub page: usize,
    pub from: usize,
    pub to: usize,
}

#[derive(Default)]
pub struct Search {
    pub query: String,
    /// The query the results belong to.
    searched: String,
    pub hits: Vec<Hit>,
    pub current: Option<usize>,
    scanned: usize,
    pub open: bool,
    pub focus: bool,
}

impl Search {
    pub fn done(&self, pages: usize) -> bool {
        self.scanned >= pages
    }
}

pub struct DocTab {
    pub id: u64,
    pub doc: Document,
    pub zoom: f32,
    pub fit: Fit,
    pub tool: Tool,
    pub nav: Option<Nav>,
    pub current_page: usize,
    pub page_input: String,
    pub search: Search,
    pub selection: Option<Selection>,
    /// Signature placement mode (after "Sign with certificate").
    pub placing: bool,
    /// The box chosen for the sign dialog.
    pub pending: Option<Placement>,
    pub selected_sig: Option<usize>,
    /// The next click on a page places a text box.
    pub placing_text: bool,
    /// The document has edits that are not saved.
    pub dirty: bool,
    /// The edited document was saved under its current path at least once.
    pub saved_once: bool,
    /// The user agreed to edit this signed document.
    pub edit_confirmed: bool,
    /// Earlier versions of the document, for Undo.
    pub history: Vec<Vec<u8>>,
    scroll_to: Option<f32>,
    drag: Option<Drag>,
    page_tops: Vec<f32>,
    viewport_h: f32,
}

/// Things the canvas asks the app to do.
pub enum ViewerEvent {
    Placed(Placement),
    /// A click in text placement mode: page and position in PDF user space.
    TextAt {
        page: usize,
        x: f64,
        y: f64,
    },
    SelectSignature(usize),
    Copy(String),
}

/// How the placement preview should look.
pub struct Preview {
    pub text: appearance::AppearanceText,
    pub preset: appearance::AppearancePreset,
    pub options: appearance::AppearanceOptions,
    pub logo_aspect: Option<f64>,
    pub logo_tex: Option<egui::TextureId>,
}

impl DocTab {
    pub fn new(id: u64, doc: Document, start_page: usize) -> Self {
        let start = start_page.min(doc.page_count().saturating_sub(1));
        Self {
            id,
            doc,
            zoom: 1.0,
            fit: Fit::Width,
            tool: Tool::Select,
            nav: None,
            current_page: start,
            page_input: (start + 1).to_string(),
            search: Search::default(),
            selection: None,
            placing: false,
            pending: None,
            selected_sig: None,
            placing_text: false,
            dirty: false,
            saved_once: false,
            edit_confirmed: false,
            history: Vec::new(),
            scroll_to: None,
            drag: None,
            page_tops: Vec::new(),
            viewport_h: 600.0,
        }
        .with_start(start)
    }

    fn with_start(mut self, page: usize) -> Self {
        if page > 0 {
            self.go_to_page(page);
        }
        self
    }

    /// Reset view state that refers to the previous version of the document
    /// after an edit replaced `doc`, and show `page` (or stay where we are).
    pub fn after_edit(&mut self, page: Option<usize>) {
        self.search = Search {
            query: self.search.query.clone(),
            open: self.search.open,
            ..Default::default()
        };
        self.selection = None;
        self.pending = None;
        self.placing = false;
        self.placing_text = false;
        self.drag = None;
        self.selected_sig = None;
        let last = self.doc.page_count().saturating_sub(1);
        self.go_to_page(page.unwrap_or(self.current_page).min(last));
    }

    /// Replace the document (after signing) while keeping the view.
    pub fn replace_document(&mut self, doc: Document) {
        self.doc = doc;
        self.search = Search {
            query: self.search.query.clone(),
            open: self.search.open,
            ..Default::default()
        };
        self.selection = None;
        self.pending = None;
        self.placing = false;
        self.drag = None;
        let page = self
            .current_page
            .min(self.doc.page_count().saturating_sub(1));
        self.go_to_page(page);
    }

    pub fn go_to_page(&mut self, page: usize) {
        let page = page.min(self.doc.page_count().saturating_sub(1));
        self.current_page = page;
        self.page_input = (page + 1).to_string();
        self.scroll_to = Some(self.page_top(page) - PAGE_MARGIN / 2.0);
    }

    /// Top of a page in content coordinates (works before the first layout too).
    fn page_top(&self, page: usize) -> f32 {
        if let Some(t) = self.page_tops.get(page) {
            return *t;
        }
        let mut y = PAGE_MARGIN;
        for i in 0..page.min(self.doc.page_count()) {
            y += self.doc.display_size(i).1 * self.zoom + PAGE_GAP;
        }
        y
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        let zoom = zoom.clamp(0.1, 8.0);
        let page = self.current_page;
        self.zoom = zoom;
        self.fit = Fit::Custom;
        self.page_tops.clear();
        self.go_to_page(page);
    }

    pub fn step_zoom(&mut self, dir: i32) {
        let cur = self.zoom;
        let z = if dir > 0 {
            ZOOM_STEPS
                .iter()
                .copied()
                .find(|z| *z > cur + 0.001)
                .unwrap_or(*ZOOM_STEPS.last().unwrap())
        } else {
            ZOOM_STEPS
                .iter()
                .rev()
                .copied()
                .find(|z| *z < cur - 0.001)
                .unwrap_or(ZOOM_STEPS[0])
        };
        self.set_zoom(z);
    }

    pub fn set_fit(&mut self, fit: Fit) {
        self.fit = fit;
        self.page_tops.clear();
        let p = self.current_page;
        self.go_to_page(p);
    }

    /// Start a new search for `query`.
    pub fn search_reset(&mut self) {
        self.search.hits.clear();
        self.search.current = None;
        self.search.scanned = 0;
        self.search.searched = self.search.query.trim().to_string();
    }

    pub fn search_step(&mut self, dir: i32) {
        let n = self.search.hits.len();
        if n == 0 {
            return;
        }
        let next = match self.search.current {
            None => 0,
            Some(c) => ((c as i64 + i64::from(dir)).rem_euclid(n as i64)) as usize,
        };
        self.search.current = Some(next);
        let page = self.search.hits[next].page;
        self.reveal_page(page);
    }

    /// Scroll to a page only if it is not already the current page.
    pub fn reveal_page(&mut self, page: usize) {
        if page != self.current_page {
            self.go_to_page(page);
        }
    }

    /// Selected text, if any.
    pub fn selected_text(&mut self) -> Option<String> {
        let s = self.selection?;
        let text = self.doc.page_text(s.page);
        Some(text.slice(s.anchor, s.head)).filter(|t| !t.is_empty())
    }

    pub fn select_all_on_page(&mut self) {
        let page = self.current_page;
        let t = self.doc.page_text(page);
        if !t.chars.is_empty() {
            self.selection = Some(Selection {
                page,
                anchor: 0,
                head: t.chars.len() - 1,
            });
        }
    }

    fn advance_search(&mut self) {
        if self.search.searched.is_empty() || self.search.done(self.doc.page_count()) {
            return;
        }
        let q = self.search.searched.clone();
        for _ in 0..SEARCH_BUDGET {
            if self.search.done(self.doc.page_count()) {
                break;
            }
            let p = self.search.scanned;
            let t = self.doc.page_text(p);
            self.search
                .hits
                .extend(
                    t.find_all(&q)
                        .into_iter()
                        .map(|(from, to)| Hit { page: p, from, to }),
                );
            self.search.scanned += 1;
            if self.search.current.is_none() && !self.search.hits.is_empty() {
                // Jump to the first hit at or after the current page.
                let cur = self.current_page;
                if let Some(i) = self.search.hits.iter().position(|h| h.page >= cur) {
                    self.search.current = Some(i);
                    let page = self.search.hits[i].page;
                    self.reveal_page(page);
                }
            }
        }
        if self.search.done(self.doc.page_count())
            && self.search.current.is_none()
            && !self.search.hits.is_empty()
        {
            self.search.current = Some(0);
            let page = self.search.hits[0].page;
            self.reveal_page(page);
        }
    }

    /// Keyboard navigation (only when no text field has focus).
    pub fn handle_keys(&mut self, ctx: &egui::Context) {
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        use egui::Key;
        let (next, prev, home, end, esc) = ctx.input(|i| {
            (
                i.key_pressed(Key::PageDown)
                    || (i.key_pressed(Key::ArrowRight) && !i.modifiers.any()),
                i.key_pressed(Key::PageUp) || (i.key_pressed(Key::ArrowLeft) && !i.modifiers.any()),
                i.key_pressed(Key::Home),
                i.key_pressed(Key::End),
                i.key_pressed(Key::Escape),
            )
        });
        let n = self.doc.page_count();
        if next && self.current_page + 1 < n {
            self.go_to_page(self.current_page + 1);
        }
        if prev && self.current_page > 0 {
            self.go_to_page(self.current_page - 1);
        }
        if home {
            self.go_to_page(0);
        }
        if end {
            self.go_to_page(n.saturating_sub(1));
        }
        if esc {
            self.placing = false;
            self.placing_text = false;
            self.drag = None;
            self.selection = None;
        }
    }

    /// Draw the pages and handle interaction.
    pub fn canvas(&mut self, ui: &mut Ui, night: bool, preview: &Preview) -> Vec<ViewerEvent> {
        let mut events = Vec::new();
        let ctx = ui.ctx().clone();
        let pal = theme::p();
        let ppp = ctx.pixels_per_point();
        self.advance_search();

        let n = self.doc.page_count();
        let max_w = (0..n)
            .map(|i| self.doc.display_size(i).0)
            .fold(1.0, f32::max);
        let avail = ui.available_size();
        self.viewport_h = avail.y;
        let fit_zoom = match self.fit {
            Fit::Width => Some((avail.x - 2.0 * PAGE_MARGIN - 14.0) / max_w),
            Fit::Page => {
                let (w, h) = self.doc.display_size(self.current_page);
                Some(
                    ((avail.x - 2.0 * PAGE_MARGIN - 14.0) / w)
                        .min((avail.y - 2.0 * PAGE_MARGIN) / h),
                )
            }
            Fit::Custom => None,
        };
        if let Some(z) = fit_zoom {
            let z = z.clamp(0.1, 8.0);
            if (z - self.zoom).abs() > 0.001 {
                self.zoom = z;
                self.page_tops.clear();
            }
        }

        // Ctrl/Cmd + wheel and pinch zoom.
        let zoom_delta = ui.input(|i| i.zoom_delta());
        if (zoom_delta - 1.0).abs() > 0.001 && ui.rect_contains_pointer(ui.max_rect()) {
            self.set_zoom(self.zoom * zoom_delta);
        }
        let zoom = self.zoom;

        let mut tops = Vec::with_capacity(n);
        let mut y = PAGE_MARGIN;
        for i in 0..n {
            tops.push(y);
            y += self.doc.display_size(i).1 * zoom + PAGE_GAP;
        }
        let total_h = y - PAGE_GAP + PAGE_MARGIN;
        self.page_tops = tops.clone();
        let content_w = (max_w * zoom + 2.0 * PAGE_MARGIN).max(avail.x);

        let mut area = egui::ScrollArea::both()
            .id_salt(("pages", self.id))
            .auto_shrink([false, false])
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Never,
                ..egui::scroll_area::ScrollSource::ALL
            });
        if let Some(y) = self.scroll_to.take() {
            area = area.vertical_scroll_offset(y.max(0.0));
        }

        let sigs: Vec<SignatureInfo> = self
            .doc
            .report
            .as_ref()
            .map(|r| r.signatures.clone())
            .unwrap_or_default();
        let changed = self.doc.changed_pages();
        let can_place = self.doc.signable.is_ok() && !self.doc.is_locked();
        let current_hit = self
            .search
            .current
            .and_then(|i| self.search.hits.get(i).copied());

        area.show_viewport(ui, |ui, viewport| {
            ui.set_min_size(vec2(content_w, total_h));
            let origin = ui.max_rect().min;
            let mut budget = RENDER_BUDGET;
            // Current page: the one under the upper third of the viewport.
            let probe = viewport.min.y + viewport.height() * 0.33;
            if let Some(p) = tops.iter().rposition(|t| *t <= probe) {
                if p != self.current_page && self.scroll_to.is_none() {
                    self.current_page = p;
                    self.page_input = (p + 1).to_string();
                }
            }

            for (page, &top) in tops.iter().enumerate() {
                let (pw, ph) = self.doc.display_size(page);
                let size = vec2(pw * zoom, ph * zoom);
                let x = ((content_w - size.x) / 2.0).max(PAGE_MARGIN);
                let local = Rect::from_min_size(Pos2::new(x, top), size);
                if !viewport.expand(300.0).intersects(local) {
                    continue;
                }
                let rect = local.translate(origin.to_vec2());
                let painter = ui.painter_at(rect.expand(16.0));

                // Shadow and paper
                painter.rect_filled(
                    rect.translate(vec2(0.0, 2.0)).expand(1.5),
                    CornerRadius::same(2),
                    Color32::from_black_alpha(if theme::is_dark() { 90 } else { 30 }),
                );
                painter.rect_filled(
                    rect,
                    CornerRadius::ZERO,
                    if night {
                        Color32::from_rgb(30, 31, 34)
                    } else {
                        Color32::WHITE
                    },
                );

                if !self.doc.has_texture(page, zoom) && budget > 0 && viewport.intersects(local) {
                    budget -= 1;
                    self.doc.render(&ctx, page, zoom, ppp, night);
                }
                let tex = self
                    .doc
                    .cached_texture(page, zoom)
                    .or_else(|| self.doc.any_texture(page))
                    .map(|t| t.id());
                match tex {
                    Some(id) => {
                        painter.image(
                            id,
                            rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    None => {
                        let msg = self
                            .doc
                            .render_errors
                            .get(&page)
                            .cloned()
                            .unwrap_or_else(|| "Rendering...".into());
                        painter.text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            msg,
                            FontId::proportional(13.0),
                            pal.muted,
                        );
                    }
                }
                if !self.doc.has_texture(page, zoom) {
                    ctx.request_repaint();
                }

                let geom = self.doc.pages[page];
                let to_screen =
                    |u: f64, v: f64| -> Pos2 { rect.min + vec2(u as f32 * zoom, v as f32 * zoom) };
                let user_rect_to_screen = |r: [f64; 4]| -> Rect {
                    let (u, v, w, h) = geom.user_rect_to_display(r);
                    Rect::from_min_max(to_screen(u, v), to_screen(u + w, v + h))
                };
                let to_user = |pos: Pos2| -> (f32, f32) {
                    let d = (pos - rect.min) / zoom;
                    let (x, y) = geom.display_to_user(f64::from(d.x), f64::from(d.y));
                    (x as f32, y as f32)
                };

                // Search hits and selection
                let hits_here: Vec<Hit> = self
                    .search
                    .hits
                    .iter()
                    .filter(|h| h.page == page)
                    .copied()
                    .collect();
                let sel_here = self.selection.filter(|s| s.page == page);
                if !hits_here.is_empty() || sel_here.is_some() {
                    let text = self.doc.page_text(page);
                    for h in &hits_here {
                        let is_current = current_hit == Some(*h);
                        for r in text.rects(h.from, h.to) {
                            let sr = user_rect_to_screen([
                                r[0] as f64,
                                r[1] as f64,
                                r[2] as f64,
                                r[3] as f64,
                            ])
                            .expand(1.0);
                            let c = if is_current {
                                Color32::from_rgba_unmultiplied(255, 140, 0, 110)
                            } else {
                                Color32::from_rgba_unmultiplied(255, 214, 0, 90)
                            };
                            painter.rect_filled(sr, CornerRadius::same(2), c);
                        }
                    }
                    if let Some(s) = sel_here {
                        for r in text.rects(s.anchor, s.head) {
                            let sr = user_rect_to_screen([
                                r[0] as f64,
                                r[1] as f64,
                                r[2] as f64,
                                r[3] as f64,
                            ]);
                            painter.rect_filled(
                                sr,
                                CornerRadius::ZERO,
                                Color32::from_rgba_unmultiplied(40, 110, 255, 70),
                            );
                        }
                    }
                }

                // Tamper locator badge
                if changed.contains(&page) {
                    let badge = Rect::from_min_size(
                        rect.right_top() + vec2(-196.0, 8.0),
                        vec2(188.0, 24.0),
                    );
                    painter.rect_filled(badge, CornerRadius::same(12), pal.bad);
                    painter.text(
                        badge.center(),
                        Align2::CENTER_CENTER,
                        "Changed after signing",
                        FontId::proportional(12.0),
                        Color32::WHITE,
                    );
                    painter.rect_stroke(
                        rect,
                        CornerRadius::ZERO,
                        Stroke::new(2.0, pal.bad),
                        StrokeKind::Outside,
                    );
                }

                // Existing signature widgets
                for (i, s) in sigs.iter().enumerate() {
                    let (Some(p), Some(r)) = (s.page, s.rect) else {
                        continue;
                    };
                    if p as usize != page {
                        continue;
                    }
                    let srect = user_rect_to_screen(r);
                    let color = theme::status_color(s.status);
                    let resp = ui.interact(
                        srect,
                        ui.scope_id().with(("sig-widget", self.id, i)),
                        Sense::click(),
                    );
                    // The signature is shown exactly as signed: no tint and no
                    // border, only an outline while it is hovered or selected.
                    if self.selected_sig == Some(i) || resp.hovered() {
                        painter.rect_stroke(
                            srect.expand(3.0),
                            CornerRadius::same(3),
                            Stroke::new(1.5, color),
                            StrokeKind::Outside,
                        );
                    }
                    if resp.clicked() {
                        events.push(ViewerEvent::SelectSignature(i));
                    }
                    resp.on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_ui(|ui| {
                            ui.label(egui::RichText::new(&s.signer_cn).strong());
                            ui.label(egui::RichText::new(s.status.label()).color(color));
                            if let Some(t) = &s.signing_time {
                                ui.label(t.replace('T', " ").replace('Z', " UTC"));
                            }
                            ui.label(
                                egui::RichText::new("Click for details")
                                    .small()
                                    .color(theme::p().muted),
                            );
                        });
                }

                // Interaction
                let resp = ui.interact(
                    rect,
                    ui.scope_id().with(("page", self.id, page)),
                    Sense::click_and_drag(),
                );
                let to_disp = |pos: Pos2| -> (f64, f64) {
                    let p = (pos - rect.min) / zoom;
                    (
                        f64::from(p.x).clamp(0.0, f64::from(pw)),
                        f64::from(p.y).clamp(0.0, f64::from(ph)),
                    )
                };
                if self.placing_text {
                    if resp.hovered() {
                        ctx.set_cursor_icon(CursorIcon::Text);
                    }
                    if resp.clicked() {
                        if let Some(pos) = resp.interact_pointer_pos() {
                            let (u, v) = to_disp(pos);
                            let (x, y) = geom.display_to_user(u, v);
                            events.push(ViewerEvent::TextAt { page, x, y });
                        }
                    }
                } else if self.placing && can_place {
                    if resp.hovered() {
                        ctx.set_cursor_icon(CursorIcon::Crosshair);
                    }
                    if resp.drag_started() {
                        if let Some(pos) = resp.interact_pointer_pos() {
                            let d = to_disp(pos);
                            self.drag = Some(Drag {
                                page,
                                start: d,
                                current: d,
                            });
                        }
                    }
                    if resp.dragged() {
                        if let (Some(pos), Some(d)) =
                            (resp.interact_pointer_pos(), self.drag.as_mut())
                        {
                            if d.page == page {
                                d.current = to_disp(pos);
                            }
                        }
                    }
                    let finish = |start: (f64, f64), end: (f64, f64)| -> Option<Placement> {
                        let (u0, v0) = (start.0.min(end.0), start.1.min(end.1));
                        let (w, h) = ((start.0 - end.0).abs(), (start.1 - end.1).abs());
                        if w >= MIN_BOX.0 && h >= MIN_BOX.1 {
                            Some(Placement {
                                page,
                                rect: geom.display_rect_to_user(u0, v0, w, h),
                            })
                        } else if w < 4.0 && h < 4.0 {
                            // A click: a default-sized box centred on the pointer.
                            let (bw, bh) = (
                                220.0f64.min(f64::from(pw) - 4.0),
                                64.0f64.min(f64::from(ph) - 4.0),
                            );
                            let u = (start.0 - bw / 2.0).clamp(0.0, f64::from(pw) - bw);
                            let v = (start.1 - bh / 2.0).clamp(0.0, f64::from(ph) - bh);
                            Some(Placement {
                                page,
                                rect: geom.display_rect_to_user(u, v, bw, bh),
                            })
                        } else {
                            None
                        }
                    };
                    if resp.drag_stopped() {
                        if let Some(d) = self.drag.take().filter(|d| d.page == page) {
                            if let Some(p) = finish(d.start, d.current) {
                                events.push(ViewerEvent::Placed(p));
                            }
                        }
                    } else if resp.clicked() {
                        if let Some(pos) = resp.interact_pointer_pos() {
                            let d = to_disp(pos);
                            if let Some(p) = finish(d, d) {
                                events.push(ViewerEvent::Placed(p));
                            }
                        }
                    }
                } else if self.tool == Tool::Hand {
                    if resp.hovered() {
                        ctx.set_cursor_icon(if resp.dragged() {
                            CursorIcon::Grabbing
                        } else {
                            CursorIcon::Grab
                        });
                    }
                    if resp.dragged() {
                        ui.scroll_with_delta(resp.drag_delta());
                    }
                } else {
                    // Text selection
                    let hover_text = resp.hover_pos().map(to_user).and_then(|(x, y)| {
                        let t = self.doc.page_text(page);
                        t.char_near(x, y, 2.0)
                    });
                    if hover_text.is_some() || resp.dragged() {
                        ctx.set_cursor_icon(CursorIcon::Text);
                    }
                    if resp.drag_started() {
                        if let Some(pos) = resp.interact_pointer_pos() {
                            let (x, y) = to_user(pos);
                            let t = self.doc.page_text(page);
                            self.selection = t.char_near(x, y, 12.0).map(|i| Selection {
                                page,
                                anchor: i,
                                head: i,
                            });
                        }
                    }
                    if resp.dragged() {
                        if let (Some(pos), Some(sel)) =
                            (resp.interact_pointer_pos(), self.selection)
                        {
                            if sel.page == page {
                                let (x, y) = to_user(pos);
                                let t = self.doc.page_text(page);
                                if let Some(i) = t.char_near(x, y, 40.0) {
                                    self.selection = Some(Selection { head: i, ..sel });
                                }
                            }
                        }
                    }
                    if resp.double_clicked() {
                        if let Some(i) = hover_text {
                            let t = self.doc.page_text(page);
                            let is_word =
                                |k: usize| t.chars.get(k).is_some_and(|c| c.ch.is_alphanumeric());
                            let (mut a, mut b) = (i, i);
                            while a > 0 && is_word(a - 1) {
                                a -= 1;
                            }
                            while is_word(b + 1) {
                                b += 1;
                            }
                            self.selection = Some(Selection {
                                page,
                                anchor: a,
                                head: b,
                            });
                        }
                    } else if resp.clicked() {
                        self.selection = None;
                    }
                    resp.context_menu(|ui| {
                        if ui
                            .add_enabled(self.selection.is_some(), egui::Button::new("Copy"))
                            .clicked()
                        {
                            if let Some(t) = self.selected_text() {
                                events.push(ViewerEvent::Copy(t));
                            }
                            ui.close();
                        }
                        if ui.button("Select all on this page").clicked() {
                            let t = self.doc.page_text(page);
                            if !t.chars.is_empty() {
                                self.selection = Some(Selection {
                                    page,
                                    anchor: 0,
                                    head: t.chars.len() - 1,
                                });
                            }
                            ui.close();
                        }
                    });
                }

                // Placement preview (live drag, or the box waiting for the sign dialog)
                let box_disp: Option<(f64, f64, f64, f64, bool)> = match self.drag {
                    Some(d) if d.page == page && self.placing => Some((
                        d.start.0.min(d.current.0),
                        d.start.1.min(d.current.1),
                        (d.start.0 - d.current.0).abs(),
                        (d.start.1 - d.current.1).abs(),
                        true,
                    )),
                    _ => self.pending.filter(|p| p.page == page).map(|p| {
                        let (u, v, w, h) = geom.user_rect_to_display(p.rect);
                        (u, v, w, h, false)
                    }),
                };
                if let Some((u, v, w, h, live)) = box_disp {
                    let prect = Rect::from_min_max(to_screen(u, v), to_screen(u + w, v + h));
                    if w >= MIN_BOX.0 && h >= MIN_BOX.1 {
                        let aspect = if preview.preset.needs_logo() {
                            preview.logo_aspect
                        } else {
                            None
                        };
                        let shapes = appearance::compose(
                            w,
                            h,
                            &preview.text,
                            preview.preset,
                            aspect,
                            &preview.options,
                        );
                        crate::paint::paint_shapes(
                            &painter,
                            prect,
                            h,
                            zoom,
                            &shapes,
                            preview.logo_tex,
                        );
                    }
                    painter.rect_stroke(
                        prect,
                        CornerRadius::ZERO,
                        Stroke::new(1.5, pal.accent.gamma_multiply(if live { 1.0 } else { 0.8 })),
                        StrokeKind::Outside,
                    );
                }
            }
        });

        // Remember a selection's text for Ctrl+C.
        let copy = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
        if copy && ctx.memory(|m| m.focused().is_none()) {
            if let Some(t) = self.selected_text() {
                events.push(ViewerEvent::Copy(t));
            }
        }
        events
    }
}

/// Icons used for the navigation rail.
pub fn nav_icon(n: Nav) -> egui_material_icons::MaterialIcon {
    match n {
        Nav::Pages => icons::ICON_GRID_VIEW,
        Nav::Bookmarks => icons::ICON_BOOKMARKS,
        Nav::Signatures => icons::ICON_SIGNATURE,
    }
}

pub fn nav_label(n: Nav) -> &'static str {
    match n {
        Nav::Pages => "Page thumbnails",
        Nav::Bookmarks => "Bookmarks",
        Nav::Signatures => "Signatures",
    }
}
