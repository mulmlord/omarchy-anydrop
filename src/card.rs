//! State of the little window that files are dragged out of.

use crate::draw::{self, CardView, RowView};
use crate::files::{self, Entry};
use crate::theme::Theme;
use std::collections::BTreeSet;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardKind {
    /// Files of a folder, or files given on the command line. Takes the keyboard for filtering.
    Files,
    /// One file whose name was just selected in a terminal. Goes away by itself.
    Chip,
    /// Things collected at the screen edge. Stays until closed.
    Shelf,
}

#[derive(Debug, Clone, Copy)]
pub struct Press {
    pub x: f64,
    pub y: f64,
    pub serial: u32,
    pub row: usize,
}

const MAX_ROWS: usize = 12;
const CHIP_H: i32 = 34;

#[derive(Clone)]
pub struct Card {
    pub id: u64,
    pub kind: CardKind,
    pub filter: String,
    pub inside: bool,
    pub press: Option<Press>,
    /// Part of a line that slow scrolling has added up to so far.
    pub scrolled: f64,
    dir: Option<PathBuf>,
    entries: Vec<Entry>,
    /// Indices into `entries` that match the filter.
    shown: Vec<usize>,
    selected: BTreeSet<usize>,
    hovered: Option<usize>,
    top: usize,
    rows: usize,
}

impl Card {
    pub fn new(kind: CardKind, dir: Option<PathBuf>, paths: Vec<PathBuf>) -> Card {
        let entries: Vec<Entry> = paths.into_iter().map(Entry::new).collect();
        let rows = entries.len().clamp(1, MAX_ROWS);
        let mut c = Card {
            id: 0,
            kind,
            filter: String::new(),
            inside: false,
            press: None,
            scrolled: 0.0,
            dir,
            entries,
            shown: vec![],
            selected: BTreeSet::new(),
            hovered: None,
            top: 0,
            rows,
        };
        c.set_filter(String::new());
        if c.dir.is_none() {
            // Files that were named one by one are meant to go together.
            c.selected = (0..c.entries.len()).collect();
        }
        c
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        self.entries.iter().map(|e| e.path.clone()).collect()
    }

    pub fn size(&self) -> (i32, i32) {
        match self.kind {
            CardKind::Chip => (files::icon_width(&self.chip_text()) + 14, CHIP_H),
            _ => (draw::CARD_W, draw::HEAD_H + self.rows as i32 * draw::ROW_H + draw::FOOT_H),
        }
    }

    fn chip_text(&self) -> String {
        self.entries.first().map(|e| e.name.clone()).unwrap_or_default()
    }

    pub fn set_filter(&mut self, f: String) {
        let hidden = f.starts_with('.') || self.dir.is_none();
        let words: Vec<String> = f.to_lowercase().split_whitespace().map(str::to_owned).collect();
        self.shown = (0..self.entries.len())
            .filter(|&i| {
                let name = self.entries[i].name.to_lowercase();
                (hidden || !name.starts_with('.')) && words.iter().all(|w| name.contains(w.as_str()))
            })
            .collect();
        self.filter = f;
        self.top = 0;
        self.hovered = None;
    }

    pub fn backspace(&mut self) {
        let mut f = self.filter.clone();
        f.pop();
        self.set_filter(f);
    }

    pub fn row_at(&self, x: f64, y: f64) -> Option<usize> {
        if self.kind == CardKind::Chip {
            return (x >= 0.0 && y >= 0.0 && !self.shown.is_empty()).then_some(0);
        }
        let row = ((y - draw::HEAD_H as f64) / draw::ROW_H as f64).floor();
        if row < 0.0 || row >= self.rows as f64 || x < 0.0 || x >= draw::CARD_W as f64 {
            return None;
        }
        self.shown.get(self.top + row as usize).copied()
    }

    pub fn on_close(&self, x: f64, y: f64) -> bool {
        self.kind != CardKind::Chip && x > (draw::CARD_W - draw::HEAD_H) as f64 && y < draw::HEAD_H as f64
    }

    /// Returns whether anything changed.
    pub fn hover(&mut self, x: f64, y: f64) -> bool {
        let new = self.row_at(x, y);
        std::mem::replace(&mut self.hovered, new) != new
    }

    pub fn click(&mut self, i: usize) -> bool {
        if !self.selected.remove(&i) {
            self.selected.insert(i);
        }
        self.kind != CardKind::Chip
    }

    pub fn scroll_by(&mut self, steps: i32) -> bool {
        let max = self.shown.len().saturating_sub(self.rows);
        let new = (self.top as i64 + steps as i64).clamp(0, max as i64) as usize;
        std::mem::replace(&mut self.top, new) != new
    }

    /// Dragging a selected row takes the whole selection along, any other row goes alone.
    pub fn dragged(&self, row: usize) -> Vec<PathBuf> {
        let rows: Vec<usize> = if self.selected.contains(&row) { self.selected.iter().copied().collect() } else { vec![row] };
        rows.iter().filter_map(|&i| self.entries.get(i)).map(|e| e.path.clone()).filter(|p| p.symlink_metadata().is_ok()).collect()
    }

    pub fn draw(&self, cx: &cairo::Context, t: &Theme) {
        let (w, h) = self.size();
        if self.kind == CardKind::Chip {
            return draw::chip(cx, t, w as f64, h as f64, &self.chip_text(), self.inside);
        }
        let title = match (&self.dir, self.kind) {
            (Some(d), _) => files::tilde(d),
            (None, CardKind::Shelf) => "Shelf".into(),
            (None, _) => files::count_label(&self.paths()),
        };
        let rows: Vec<RowView> = self.shown[self.top..]
            .iter()
            .take(self.rows)
            .map(|&i| {
                let e = &self.entries[i];
                RowView {
                    name: &e.name,
                    info: &e.info,
                    is_dir: e.is_dir,
                    hovered: self.hovered == Some(i),
                    selected: self.selected.contains(&i),
                }
            })
            .collect();
        let n = self.shown.len();
        let hint = match self.kind {
            CardKind::Files if self.dir.is_some() => "drag out - click selects - type to filter - Esc",
            _ => "drag out - click selects",
        };
        draw::card(cx, t, &CardView {
            size: (w, h),
            title: &title,
            filter: &self.filter,
            hint,
            empty: if self.filter.is_empty() { "nothing here" } else { "nothing matches" },
            rows: &rows,
            scroll: (n > self.rows).then(|| (self.top as f64 / n as f64, self.rows as f64 / n as f64)),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(kind: CardKind, dir: bool, n: usize) -> Card {
        let paths = (0..n).map(|i| PathBuf::from(format!("/usr/bin/f{i:02}"))).collect();
        Card::new(kind, dir.then(|| "/usr/bin".into()), paths)
    }
    fn y(row: i32) -> f64 {
        (draw::HEAD_H + row * draw::ROW_H + 5) as f64
    }

    #[test]
    fn rows_scroll_and_filter() {
        let mut c = card(CardKind::Files, true, 40);
        assert_eq!(c.row_at(50.0, y(0)), Some(0));
        assert_eq!(c.row_at(50.0, 5.0), None);
        assert_eq!(c.row_at(50.0, y(12)), None);
        assert!(c.scroll_by(5) && c.row_at(50.0, y(0)) == Some(5));
        assert!(c.scroll_by(500) && c.row_at(50.0, y(11)) == Some(39));
        assert!(!c.scroll_by(1));
        c.set_filter("F3 7".into());
        assert_eq!(c.row_at(50.0, y(0)), Some(37));
        assert_eq!(c.row_at(50.0, y(1)), None);
        c.backspace();
        c.backspace();
        assert_eq!(c.filter, "F3");
    }

    #[test]
    fn hidden_files_only_on_request() {
        let mut c = Card::new(CardKind::Files, Some("/x".into()), vec!["/x/.env".into(), "/x/a".into()]);
        assert_eq!(c.shown, [1]);
        c.set_filter(".e".into());
        assert_eq!(c.shown, [0]);
        assert_eq!(Card::new(CardKind::Files, None, vec!["/x/.env".into()]).shown, [0]);
    }

    #[test]
    fn a_drag_takes_the_selection_along() {
        let paths: Vec<PathBuf> = ["/usr", "/etc", "/var"].map(PathBuf::from).to_vec();
        let mut c = Card::new(CardKind::Files, Some("/".into()), paths.clone());
        assert_eq!(c.dragged(1), [paths[1].clone()]);
        c.click(0);
        c.click(2);
        assert_eq!(c.dragged(0), [paths[0].clone(), paths[2].clone()]);
        assert_eq!(c.dragged(1), [paths[1].clone()]);
        c.click(2);
        assert_eq!(c.dragged(0), [paths[0].clone()]);
        assert_eq!(Card::new(CardKind::Files, None, paths.clone()).dragged(1), paths);
        assert!(card(CardKind::Shelf, false, 2).dragged(0).is_empty(), "files that are gone cannot be dragged");
    }
}
