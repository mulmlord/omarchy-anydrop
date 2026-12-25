//! Everything that gets painted. All coordinates are logical pixels; the caller has already scaled the context.

use crate::geom::Rect;
use crate::theme::{Rgb, Theme};
use cairo::Context;
use pango::{EllipsizeMode, FontDescription, Layout};
use std::f64::consts::PI;

const FONT: &str = "monospace";

pub enum Align {
    Left,
    Center,
    Right,
}

pub struct Text<'a> {
    pub text: &'a str,
    pub size: f64,
    pub bold: bool,
    pub color: Rgb,
    pub alpha: f64,
}

impl<'a> Text<'a> {
    pub fn new(text: &'a str, size: f64, color: Rgb) -> Text<'a> {
        Text { text, size, bold: false, color, alpha: 1.0 }
    }
    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    fn layout(&self, cx: &Context, max_w: f64) -> Layout {
        let l = pangocairo::functions::create_layout(cx);
        let mut f = FontDescription::from_string(FONT);
        f.set_absolute_size(self.size * pango::SCALE as f64);
        if self.bold {
            f.set_weight(pango::Weight::Bold);
        }
        l.set_font_description(Some(&f));
        l.set_single_paragraph_mode(true);
        l.set_text(self.text);
        l.set_width((max_w.max(1.0) * pango::SCALE as f64) as i32);
        l.set_ellipsize(EllipsizeMode::Middle);
        l
    }

    pub fn width(&self, cx: &Context) -> f64 {
        self.layout(cx, 4000.0).pixel_size().0 as f64
    }

    /// Draws one line inside `w`, vertically centred on `cy`. Returns the width used.
    pub fn draw(&self, cx: &Context, x: f64, cy: f64, w: f64, align: Align) -> f64 {
        let l = self.layout(cx, w);
        let (tw, th) = l.pixel_size();
        let tx = match align {
            Align::Left => x,
            Align::Center => x + (w - tw as f64) / 2.0,
            Align::Right => x + w - tw as f64,
        };
        color(cx, self.color, self.alpha);
        cx.move_to(tx, cy - th as f64 / 2.0);
        pangocairo::functions::show_layout(cx, &l);
        tw as f64
    }
}

fn color(cx: &Context, c: Rgb, a: f64) {
    cx.set_source_rgba(c.0, c.1, c.2, a);
}

pub fn rounded(cx: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0);
    cx.new_sub_path();
    cx.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cx.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cx.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cx.arc(x + r, y + r, r, PI, 1.5 * PI);
    cx.close_path();
}

fn boxed(cx: &Context, r: (f64, f64, f64, f64), radius: f64, fill: (Rgb, f64), stroke: Option<(Rgb, f64, f64)>) {
    rounded(cx, r.0, r.1, r.2, r.3, radius);
    color(cx, fill.0, fill.1);
    let _ = cx.fill();
    if let Some((c, a, width)) = stroke {
        let o = width / 2.0;
        rounded(cx, r.0 + o, r.1 + o, r.2 - width, r.3 - width, radius - o);
        color(cx, c, a);
        cx.set_line_width(width);
        let _ = cx.stroke();
    }
}

/// The parts of a pane that take a drop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Save,
    Name,
    Paste,
}

pub struct Buttons {
    pub paste: Rect,
    /// Not there if there is no room for two.
    pub name: Option<Rect>,
}

/// The buttons inside a pane: centred near the bottom, away from every edge.
/// `None` when the pane is too small to hold any.
pub fn buttons(pane: &Rect) -> Option<Buttons> {
    const H: i32 = 44;
    const GAP: i32 = 12;
    let room = pane.w - 96;
    if room < 150 || pane.h < 170 {
        return None;
    }
    let (w, y) = (room.min(300), pane.bottom() - 40 - H);
    let half = ((room - GAP) / 2).min(240);
    let paste = Rect::new(pane.x + (pane.w - w) / 2, y, w, H);
    Some(if pane.h >= 230 {
        Buttons { paste, name: Some(Rect { y: y - GAP - H, ..paste }) }
    } else if half >= 150 {
        let mid = pane.x + pane.w / 2;
        Buttons { paste: Rect::new(mid + GAP / 2, y, half, H), name: Some(Rect::new(mid - GAP / 2 - half, y, half, H)) }
    } else {
        Buttons { paste, name: None }
    })
}

pub struct PaneView<'a> {
    pub rect: Rect,
    pub title: &'a str,
    pub detail: &'a str,
    pub warn: bool,
    pub paste: Option<&'a str>,
    pub name: Option<&'a str>,
    /// Where in this pane the pointer is.
    pub over: Option<Part>,
}

pub fn pane(cx: &Context, t: &Theme, v: &PaneView) {
    let r = v.rect.inset(3);
    if r.is_empty() {
        return;
    }
    let f = (r.x as f64, r.y as f64, r.w as f64, r.h as f64);
    let accent = if v.warn { t.bad } else { t.accent };
    let active = v.over == Some(Part::Save);
    let (fill, line) = if active { (0.86, 2.0) } else if v.over.is_some() { (0.80, 1.0) } else { (0.55, 1.0) };
    boxed(cx, f, 10.0, (t.bg, fill), Some((accent, if active { 1.0 } else { 0.45 }, line)));

    let alpha = if v.over.is_some() { 1.0 } else { 0.8 };
    let mut bottom = r.bottom();
    if let Some(b) = buttons(&v.rect) {
        for (rect, label, part) in [(Some(b.paste), v.paste, Part::Paste), (b.name, v.name, Part::Name)] {
            let (Some(b), Some(label)) = (rect, label) else { continue };
            bottom = bottom.min(b.y - 8);
            let bf = (b.x as f64, b.y as f64, b.w as f64, b.h as f64);
            let (fill, c, a) = if v.over == Some(part) { (t.accent, t.bg, 1.0) } else { (t.raised, t.fg, alpha) };
            boxed(cx, bf, 8.0, (fill, a), Some((accent, 0.6 * a, 1.0)));
            let room = bf.2 - 16.0;
            let label = if Text::new(label, 13.0, c).width(cx) > room { label.trim_end_matches(" instead") } else { label };
            Text { alpha: a, ..Text::new(label, 13.0, c) }.draw(cx, bf.0 + 8.0, bf.1 + bf.3 / 2.0, room, Align::Center);
        }
    }
    let mid = f.1 + (bottom as f64 - f.1) / 2.0;
    let (w, x) = (f.2 - 24.0, f.0 + 12.0);
    let size = if f.2 < 260.0 { 13.0 } else { 17.0 };
    let title = Text { alpha, ..Text::new(v.title, size, t.fg).bold() };
    if v.detail.is_empty() || f.3 < 64.0 {
        title.draw(cx, x, mid, w, Align::Center);
    } else {
        title.draw(cx, x, mid - 13.0, w, Align::Center);
        let c = if v.warn { t.bad } else { t.dim };
        Text { alpha, ..Text::new(v.detail, 13.0, c) }.draw(cx, x, mid + 13.0, w, Align::Center);
    }
}

pub fn warm_up(t: &Theme) {
    let Ok(s) = cairo::ImageSurface::create(cairo::Format::ARgb32, 400, 300) else { return };
    let Ok(cx) = Context::new(&s) else { return };
    let rect = Rect::new(0, 0, 400, 300);
    pane(&cx, t, &PaneView { rect, title: "Save in ~/…", detail: "x", warn: false, paste: Some("paste the path instead"), name: Some("choose a name"), over: Some(Part::Save) });
}

/// Result line shown for a moment at the bottom of the pane that received the drop.
pub fn toast(cx: &Context, t: &Theme, pane: &Rect, text: &str, ok: bool) {
    let label = Text::new(text, 13.0, t.fg);
    let w = (label.width(cx) + 44.0).min(pane.w as f64 - 16.0);
    if w < 40.0 {
        return;
    }
    let (x, y) = (pane.x as f64 + (pane.w as f64 - w) / 2.0, pane.bottom() as f64 - 46.0);
    let c = if ok { t.good } else { t.bad };
    boxed(cx, (x, y, w, 34.0), 8.0, (t.raised, 0.97), Some((c, 0.9, 1.0)));
    cx.arc(x + 17.0, y + 17.0, 4.0, 0.0, 2.0 * PI);
    color(cx, c, 1.0);
    let _ = cx.fill();
    label.draw(cx, x + 29.0, y + 17.0, w - 39.0, Align::Left);
}

/// What follows the pointer while something is dragged out of a card.
pub fn drag_icon(cx: &Context, t: &Theme, w: f64, h: f64, text: &str) {
    boxed(cx, (0.0, 0.0, w, h), 8.0, (t.raised, 0.97), Some((t.accent, 1.0, 1.0)));
    Text::new(text, 13.0, t.fg).draw(cx, 12.0, h / 2.0, w - 24.0, Align::Center);
}

/// The handle that appears next to a file name selected in a terminal.
pub fn chip(cx: &Context, t: &Theme, w: f64, h: f64, text: &str, hovered: bool) {
    let edge = if hovered { (t.accent, 1.0, 2.0) } else { (t.accent, 0.7, 1.0) };
    boxed(cx, (0.0, 0.0, w, h), 8.0, (t.raised, 0.98), Some(edge));
    color(cx, t.accent, 1.0);
    for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1), (0, 2), (1, 2)] {
        cx.arc(12.0 + i as f64 * 5.0, h / 2.0 - 5.0 + j as f64 * 5.0, 1.3, 0.0, 2.0 * PI);
        let _ = cx.fill();
    }
    Text::new(text, 13.0, t.fg).draw(cx, 26.0, h / 2.0, w - 38.0, Align::Left);
}

pub const CARD_W: i32 = 400;
pub const ROW_H: i32 = 30;
pub const HEAD_H: i32 = 44;
pub const FOOT_H: i32 = 30;

pub struct RowView<'a> {
    pub name: &'a str,
    pub info: &'a str,
    pub is_dir: bool,
    pub hovered: bool,
    pub selected: bool,
}

pub struct CardView<'a> {
    pub size: (i32, i32),
    pub title: &'a str,
    pub filter: &'a str,
    pub hint: &'a str,
    pub empty: &'a str,
    pub rows: &'a [RowView<'a>],
    /// Position and length of the scroll thumb as fractions, if there is more than fits.
    pub scroll: Option<(f64, f64)>,
}

pub fn card(cx: &Context, t: &Theme, v: &CardView) {
    let (w, h) = (v.size.0 as f64, v.size.1 as f64);
    boxed(cx, (0.0, 0.0, w, h), 10.0, (t.bg, 0.98), Some((t.accent, 0.5, 1.0)));
    let head = HEAD_H as f64;
    close_mark(cx, t, w);
    if v.filter.is_empty() {
        Text::new(v.title, 14.0, t.fg).bold().draw(cx, 14.0, head / 2.0, w - 14.0 - head, Align::Left);
    } else {
        let used = Text::new(v.filter, 14.0, t.accent).bold().draw(cx, 14.0, head / 2.0, w * 0.5, Align::Left);
        Text::new(v.title, 12.0, t.dim).draw(cx, 24.0 + used, head / 2.0, w - 24.0 - head - used, Align::Right);
    }
    if v.rows.is_empty() {
        let mid = head + (h - head - FOOT_H as f64) / 2.0;
        Text::new(v.empty, 13.0, t.dim).draw(cx, 14.0, mid, w - 28.0, Align::Center);
    }
    for (i, r) in v.rows.iter().enumerate() {
        let y = head + i as f64 * ROW_H as f64;
        let cy = y + ROW_H as f64 / 2.0;
        if r.selected || r.hovered {
            let fill = if r.selected { (t.accent, 0.28) } else { (t.raised, 1.0) };
            boxed(cx, (6.0, y + 1.0, w - 12.0, ROW_H as f64 - 2.0), 6.0, fill, None);
        }
        icon(cx, 15.0, cy - 7.0, if r.is_dir { t.accent } else { t.dim }, r.is_dir);
        let info = Text::new(r.info, 11.0, t.dim);
        let iw = info.draw(cx, w - 124.0, cy, 110.0, Align::Right);
        Text::new(r.name, 13.0, t.fg).draw(cx, 40.0, cy, w - 40.0 - iw - 26.0, Align::Left);
    }
    if let Some((at, len)) = v.scroll {
        let track = h - head - FOOT_H as f64;
        rounded(cx, w - 5.0, head + at * track, 3.0, (len * track).max(12.0), 1.5);
        color(cx, t.dim, 0.7);
        let _ = cx.fill();
    }
    Text::new(v.hint, 11.0, t.dim).draw(cx, 14.0, h - FOOT_H as f64 / 2.0, w - 28.0, Align::Left);
}

pub const NAME_W: i32 = 440;
pub const NAME_H: i32 = 118;
/// Left edge, middle and width of the text in the field.
pub const NAME_FIELD: (f64, f64, f64) = (24.0, 63.0, NAME_W as f64 - 48.0);
const FIELD_SIZE: f64 = 14.0;

pub struct NameView<'a> {
    pub title: &'a str,
    pub place: &'a str,
    pub text: &'a str,
    pub empty: &'a str,
    pub cursor: usize,
    pub selection: (usize, usize),
    pub scroll: f64,
    pub result: &'a str,
    pub cancel: &'a str,
}

pub fn name_card(cx: &Context, t: &Theme, v: &NameView) {
    let (w, h, head) = (NAME_W as f64, NAME_H as f64, HEAD_H as f64);
    boxed(cx, (0.0, 0.0, w, h), 10.0, (t.bg, 0.98), Some((t.accent, 0.8, 1.0)));
    close_mark(cx, t, w);
    let used = Text::new(v.title, 14.0, t.fg).bold().draw(cx, 14.0, head / 2.0, w * 0.6, Align::Left);
    Text::new(v.place, 12.0, t.dim).draw(cx, 28.0 + used, head / 2.0, w - 28.0 - head - used, Align::Right);

    let (x, mid, room) = NAME_FIELD;
    boxed(cx, (12.0, mid - 18.0, w - 24.0, 36.0), 6.0, (t.raised, 1.0), Some((t.accent, 1.0, 1.0)));
    if v.text.is_empty() {
        Text::new(v.empty, FIELD_SIZE, t.dim).draw(cx, x + 4.0, mid, room, Align::Left);
    }
    let _ = cx.save();
    cx.rectangle(x - 2.0, mid - 17.0, room + 4.0, 34.0);
    cx.clip();
    let line = Text::new(v.text, FIELD_SIZE, t.fg);
    let layout = line.layout(cx, ENDLESS);
    let at = |i: usize| x - v.scroll + layout.index_to_pos(i as i32).x() as f64 / pango::SCALE as f64;
    let (a, b) = (at(v.selection.0), at(v.selection.1));
    if b > a {
        cx.rectangle(a, mid - 11.0, b - a, 22.0);
        color(cx, t.accent, 0.4);
        let _ = cx.fill();
    }
    line.draw(cx, x - v.scroll, mid, ENDLESS, Align::Left);
    cx.rectangle(at(v.cursor) - 0.75, mid - 11.0, 1.5, 22.0);
    color(cx, t.accent, 1.0);
    let _ = cx.fill();
    let _ = cx.restore();

    let foot = h - 18.0;
    let used = Text::new(v.cancel, 11.0, t.dim).draw(cx, 14.0, foot, w - 28.0, Align::Right);
    Text::new(v.result, 11.0, t.fg).draw(cx, 14.0, foot, w - 48.0 - used, Align::Left);
}

/// Wide enough for any file name, so that nothing gets shortened.
const ENDLESS: f64 = 100_000.0;

/// How far right of its beginning the text has its `i`th byte.
pub fn text_x(text: &str, i: usize) -> f64 {
    measure(text, |l| l.index_to_pos(i as i32).x() as f64 / pango::SCALE as f64).unwrap_or(0.0)
}

/// The byte offset of the gap between two letters that is nearest to `x`.
pub fn text_at(text: &str, x: f64) -> usize {
    let hit = measure(text, |l| l.xy_to_index((x * pango::SCALE as f64) as i32, 0));
    let Some((_, i, trailing)) = hit else { return 0 };
    let i = (i as usize).min(text.len());
    i + text[i..].chars().take(trailing as usize).map(char::len_utf8).sum::<usize>()
}

fn measure<T>(text: &str, f: impl Fn(&Layout) -> T) -> Option<T> {
    let s = cairo::ImageSurface::create(cairo::Format::A8, 1, 1).ok()?;
    let cx = Context::new(&s).ok()?;
    Some(f(&Text::new(text, FIELD_SIZE, Rgb(0.0, 0.0, 0.0)).layout(&cx, ENDLESS)))
}

/// The cross in the upper right corner of a card.
fn close_mark(cx: &Context, t: &Theme, w: f64) {
    let (x, y) = (w - HEAD_H as f64 / 2.0, HEAD_H as f64 / 2.0);
    for d in [-1.0, 1.0] {
        cx.move_to(x - 4.0, y - 4.0 * d);
        cx.line_to(x + 4.0, y + 4.0 * d);
    }
    color(cx, t.dim, 1.0);
    cx.set_line_width(1.5);
    let _ = cx.stroke();
}

/// A 14 px sheet or folder, drawn so that no icon font is needed.
fn icon(cx: &Context, x: f64, y: f64, c: Rgb, dir: bool) {
    cx.new_path();
    if dir {
        for (px, py) in [(0.0, 2.0), (5.0, 2.0), (6.5, 4.0), (14.0, 4.0), (14.0, 13.0), (0.0, 13.0)] {
            cx.line_to(x + px, y + py);
        }
    } else {
        for (px, py) in [(2.0, 0.5), (8.5, 0.5), (12.0, 4.0), (12.0, 13.5), (2.0, 13.5)] {
            cx.line_to(x + px, y + py);
        }
    }
    cx.close_path();
    color(cx, c, if dir { 0.9 } else { 0.35 });
    let _ = cx.fill_preserve();
    color(cx, c, 1.0);
    cx.set_line_width(1.0);
    let _ = cx.stroke();
}
