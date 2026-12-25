//! Naming a dropped file: the little window with a text field, and what the file ends up being called.

use crate::draw::{self, NameView};
use crate::store::stem_len;
use crate::theme::Theme;
use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers};
use std::path::Path;

/// Longer names do not exist on Linux file systems.
const MAX: usize = 255;

/// The name a file has without the user's doing.
#[derive(Debug, Clone, PartialEq)]
pub struct Own {
    pub name: String,
    pub is_dir: bool,
}

impl Own {
    pub fn of(p: &Path) -> Own {
        Own { name: p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned(), is_dir: p.is_dir() }
    }

    fn ext(&self) -> &str {
        if self.is_dir { "" } else { ext(&self.name) }
    }
}

/// `.pdf`, `.tar.gz` or `.code-workspace`; nothing for `Invoice 12.2026` or `Dr. Who`.
fn ext(name: &str) -> &str {
    let last = name.rsplit('.').next().unwrap_or("");
    let looks_right = last.len() <= 20 && last.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && last.chars().any(|c| c.is_ascii_alphabetic());
    if looks_right { &name[stem_len(name.as_bytes())..] } else { "" }
}

/// Whether someone who types this means the end of it as an extension: `cat.png` yes, `St.Gallen` and `J.Smith` no.
fn has_ext(typed: &str, own: &str) -> bool {
    let e = ext(typed);
    let word = e.starts_with(|c| c == '.') && e[1..].starts_with(|c: char| c.is_ascii_uppercase()) && e.contains(|c: char| c.is_ascii_lowercase());
    !e.is_empty() && (e.eq_ignore_ascii_case(own) || (!word && e.len() <= 11))
}

/// What a file is called when `typed` was entered for it. `None`: it keeps its name.
/// An extension that was left out is added again, unless the name ends in a dot.
fn given(typed: &str, own: &Own) -> Option<String> {
    let t = typed.trim();
    if t.is_empty() {
        return None;
    }
    let name = if own.is_dir || t.starts_with('.') || has_ext(t, own.ext()) {
        t.to_owned()
    } else if let Some(bare) = t.strip_suffix('.') {
        bare.trim_end().to_owned()
    } else {
        format!("{t}{}", own.ext())
    };
    (!matches!(name.as_str(), "" | "." | "..") && name != own.name).then_some(name)
}

/// The same for all files of one drop: several share the name and get numbers, each keeps its extension.
fn given_all(typed: &str, owns: &[Own]) -> Vec<Option<String>> {
    if let [one] = owns {
        return vec![given(typed, one)];
    }
    let t = typed.trim().trim_end_matches('.');
    let same = |o: &Own| !o.ext().is_empty() && o.ext().eq_ignore_ascii_case(ext(t));
    let stem = if owns.iter().any(same) { t[..t.len() - ext(t).len()].trim_end() } else { t };
    if stem.is_empty() {
        return vec![None; owns.len()];
    }
    let digits = owns.len().to_string().len();
    owns.iter().enumerate().map(|(i, o)| Some(format!("{stem} {:0digits$}{}", i + 1, o.ext()))).collect()
}

/// What was entered, possibly before it was known what the files are really called.
#[derive(Debug, Clone)]
pub struct Wish {
    typed: String,
    guess: Vec<Own>,
}

impl Wish {
    pub fn names(&self, real: &[Own]) -> Vec<Option<String>> {
        given_all(&corrected(&self.typed, &self.guess, real), real)
    }
}

/// The extension in the field may be a guess that the server's answer has proved wrong since.
fn corrected(typed: &str, guess: &[Own], real: &[Own]) -> String {
    if let ([g], [r]) = (guess, real)
        && !g.ext().is_empty()
        && g.ext() != r.ext()
        && let Some(stem) = typed.strip_suffix(g.ext())
    {
        return format!("{stem}{}", r.ext());
    }
    typed.to_owned()
}

/// One line of text with a cursor and a selection. Positions are byte offsets.
#[derive(Debug, Clone, Default)]
pub struct Field {
    pub text: String,
    pub cursor: usize,
    /// The other end of the selection.
    pub anchor: usize,
    /// How far the text is moved to the left to keep the cursor in sight.
    pub scroll: f64,
}

impl Field {
    pub fn selection(&self) -> (usize, usize) {
        (self.cursor.min(self.anchor), self.cursor.max(self.anchor))
    }

    fn go(&mut self, to: usize, select: bool) {
        self.cursor = to;
        if !select {
            self.anchor = to;
        }
    }

    pub fn insert(&mut self, s: &str) {
        // Neither part of a path nor anything that makes a name look like another one.
        let bad = |c: char| c == '/' || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        let mut new: String = s.trim_matches(['\n', '\r']).chars().map(|c| if c.is_control() { ' ' } else { c }).filter(|&c| !bad(c)).collect();
        let (a, b) = self.selection();
        let room = MAX.saturating_sub(self.text.len() - (b - a));
        while new.len() > room {
            new.pop();
        }
        self.text.replace_range(a..b, &new);
        self.go(a + new.len(), false);
    }

    /// Deletes the selection, or what is between the cursor and `to`.
    fn erase(&mut self, to: usize) {
        if self.cursor == self.anchor {
            self.anchor = to;
        }
        self.insert("");
    }

    fn left(&self) -> usize {
        self.text[..self.cursor].char_indices().next_back().map_or(0, |(i, _)| i)
    }
    fn right(&self) -> usize {
        self.text[self.cursor..].chars().next().map_or(self.cursor, |c| self.cursor + c.len_utf8())
    }
    fn word_left(&self) -> usize {
        let t = self.text[..self.cursor].trim_end_matches(|c: char| !c.is_alphanumeric());
        t.trim_end_matches(char::is_alphanumeric).len()
    }
    fn word_right(&self) -> usize {
        let t = self.text[self.cursor..].trim_start_matches(|c: char| !c.is_alphanumeric());
        self.text.len() - t.trim_start_matches(char::is_alphanumeric).len()
    }

    /// Returns whether the key meant anything here.
    fn key(&mut self, key: Keysym, typed: Option<&str>, m: &Modifiers) -> bool {
        let (a, b) = self.selection();
        let jump = a != b && !m.shift;
        match key {
            Keysym::Left if m.ctrl => self.go(self.word_left(), m.shift),
            Keysym::Right if m.ctrl => self.go(self.word_right(), m.shift),
            Keysym::Left => self.go(if jump { a } else { self.left() }, m.shift),
            Keysym::Right => self.go(if jump { b } else { self.right() }, m.shift),
            Keysym::Home | Keysym::Up => self.go(0, m.shift),
            Keysym::End | Keysym::Down => self.go(self.text.len(), m.shift),
            Keysym::BackSpace => self.erase(if m.ctrl { self.word_left() } else { self.left() }),
            Keysym::Delete => self.erase(if m.ctrl { self.word_right() } else { self.right() }),
            Keysym::a if m.ctrl => (self.anchor, self.cursor) = (0, self.text.len()),
            Keysym::w if m.ctrl => self.erase(self.word_left()),
            Keysym::u if m.ctrl => self.erase(0),
            _ if m.ctrl || m.alt || m.logo => return false,
            _ => match typed.filter(|t| !t.is_empty() && !t.chars().any(char::is_control)) {
                Some(t) => self.insert(t),
                None => return false,
            },
        }
        true
    }

    fn follow(&mut self, width: f64) {
        let (at, end) = (draw::text_x(&self.text, self.cursor), draw::text_x(&self.text, self.text.len()));
        self.scroll = self.scroll.clamp((at - width).max(0.0), at).min((end - width).max(0.0));
    }
}

/// What a key asks for beyond editing.
#[derive(Debug, PartialEq)]
pub enum Act {
    Take,
    Cancel,
    Paste,
    Redraw,
    Nothing,
}

#[derive(Clone)]
pub struct NameCard {
    /// The drop it belongs to.
    pub zone: u64,
    /// The button went down in the field: moving the pointer selects.
    pub selecting: bool,
    field: Field,
    owns: Vec<Own>,
    place: String,
    /// The user has changed the text, so it is not to be replaced any more.
    touched: bool,
}

impl NameCard {
    pub fn new(zone: u64, owns: Vec<Own>, place: String) -> NameCard {
        let mut c = NameCard { zone, selecting: false, field: Field::default(), owns: vec![], place, touched: false };
        c.set_owns(owns);
        c
    }

    /// Called again when the files have arrived and their real names are known.
    pub fn set_owns(&mut self, owns: Vec<Own>) {
        if self.touched {
            let text = corrected(&self.field.text, &self.owns, &owns);
            if text != self.field.text {
                let end = text.len() - owns[0].ext().len();
                self.field = Field { text, cursor: self.field.cursor.min(end), anchor: self.field.anchor.min(end), scroll: self.field.scroll };
            }
        } else {
            let (text, end) = match &owns[..] {
                [one] => (one.name.clone(), one.name.len() - one.ext().len()),
                _ => (String::new(), 0),
            };
            self.field = Field { text, cursor: end, anchor: 0, scroll: 0.0 };
        }
        self.owns = owns;
        self.field.follow(draw::NAME_FIELD.2);
    }

    /// The name in the field. What is left when the part before the extension was deleted is none.
    fn entered(&self) -> &str {
        let rest = self.field.cursor == 0 && matches!(&self.owns[..], [one] if one.ext() == self.field.text);
        if rest { "" } else { &self.field.text }
    }

    pub fn wish(&self) -> Option<Wish> {
        self.touched.then(|| Wish { typed: self.entered().to_owned(), guess: self.owns.clone() })
    }

    pub fn key(&mut self, key: Keysym, typed: Option<&str>, m: &Modifiers) -> Act {
        match key {
            Keysym::Return | Keysym::KP_Enter => return Act::Take,
            Keysym::Escape => return Act::Cancel,
            Keysym::v | Keysym::V if m.ctrl => return Act::Paste,
            Keysym::Insert if m.shift => return Act::Paste,
            _ => {}
        }
        self.edit(|f| f.key(key, typed, m))
    }

    pub fn paste(&mut self, text: &str) {
        self.edit(|f| {
            f.insert(text);
            true
        });
    }

    fn edit(&mut self, f: impl FnOnce(&mut Field) -> bool) -> Act {
        let before = self.field.text.clone();
        if !f(&mut self.field) {
            return Act::Nothing;
        }
        self.touched |= self.field.text != before;
        self.field.follow(draw::NAME_FIELD.2);
        Act::Redraw
    }

    pub fn on_close(&self, x: f64, y: f64) -> bool {
        x > (draw::NAME_W - draw::HEAD_H) as f64 && y < draw::HEAD_H as f64
    }

    /// Puts the cursor where the pointer is.
    pub fn point(&mut self, x: f64, select: bool) {
        let at = draw::text_at(&self.field.text, x - draw::NAME_FIELD.0 + self.field.scroll);
        self.field.go(at, select);
        self.field.follow(draw::NAME_FIELD.2);
    }

    pub fn draw(&self, cx: &cairo::Context, t: &Theme) {
        let many = self.owns.len() != 1;
        let title = if many { format!("One name for {} files", self.owns.len()) } else { "Name".to_owned() };
        let result = match &given_all(self.entered(), &self.owns)[..] {
            [Some(n)] => format!("Enter: {n}"),
            [Some(a), Some(b), ..] => format!("Enter: {a}, {b}{}", if self.owns.len() > 2 { ", ..." } else { "" }),
            _ if many => "Enter: they keep their names".to_owned(),
            _ => "Enter: it keeps its name".to_owned(),
        };
        draw::name_card(cx, t, &NameView {
            title: &title,
            place: &self.place,
            text: &self.field.text,
            empty: "type a name",
            cursor: self.field.cursor,
            selection: self.field.selection(),
            scroll: self.field.scroll,
            result: &result,
            cancel: if many { "Esc: keep the names" } else { "Esc: keep the name" },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(n: &str) -> Own {
        Own { name: n.into(), is_dir: false }
    }
    fn card(names: &[&str]) -> NameCard {
        NameCard::new(1, names.iter().map(|n| file(n)).collect(), String::new())
    }
    fn mods(ctrl: bool, shift: bool) -> Modifiers {
        Modifiers { ctrl, shift, ..Default::default() }
    }
    fn typed(c: &mut NameCard, s: &str) {
        for ch in s.chars() {
            assert_eq!(c.key(Keysym::from_char(ch), Some(&ch.to_string()), &mods(false, false)), Act::Redraw);
        }
    }
    fn names(c: &NameCard, real: &[&str]) -> Vec<Option<String>> {
        c.wish().map_or(vec![], |w| w.names(&real.iter().map(|n| file(n)).collect::<Vec<_>>()))
    }

    #[test]
    fn a_typed_name_becomes_a_file_name() {
        for (typed, own, want) in [
            ("cat.jpg", "IMG_1.jpg", Some("cat.jpg")),
            ("cat", "IMG_1.jpg", Some("cat.jpg")),
            (" cat ", "IMG_1.jpg", Some("cat.jpg")),
            ("cat.", "IMG_1.jpg", Some("cat")),
            ("cat.png", "IMG_1.jpg", Some("cat.png")),
            ("backup", "a.tar.gz", Some("backup.tar.gz")),
            ("Invoice 12.2026", "scan.pdf", Some("Invoice 12.2026.pdf")),
            ("Dr. Who", "scan.pdf", Some("Dr. Who.pdf")),
            (".env", "env.txt", Some(".env")),
            ("notes", "README", Some("notes")),
            ("notes", "Report 1.5", Some("notes")),
            ("Größe ß", "x.txt", Some("Größe ß.txt")),
            ("IMG_1.jpg", "IMG_1.jpg", None),
            ("IMG_1", "IMG_1.jpg", None),
            (".gitignore", "Node.gitignore", Some(".gitignore")),
            ("St.Gallen", "a.jpg", Some("St.Gallen.jpg")),
            ("J.Smith", "scan.pdf", Some("J.Smith.pdf")),
            ("tool.AppImage", "x.AppImage", Some("tool.AppImage")),
            ("work", "a b.code-workspace", Some("work.code-workspace")),
            ("a.JPG", "x.jpg", Some("a.JPG")),
            ("", "IMG_1.jpg", None),
            ("  ", "IMG_1.jpg", None),
            (".", "IMG_1.jpg", None),
            ("..", "IMG_1.jpg", None),
        ] {
            assert_eq!(given(typed, &file(own)).as_deref(), want, "{typed:?} for {own:?}");
        }
        let folder = Own { name: "v1.x".into(), is_dir: true };
        assert_eq!(given("v2", &folder).as_deref(), Some("v2"));
    }

    #[test]
    fn several_files_share_the_name() {
        let owns = [file("a.jpg"), file("b.tar.gz"), Own { name: "c.d".into(), is_dir: true }];
        let all = |t: &str| given_all(t, &owns).into_iter().flatten().collect::<Vec<_>>();
        assert_eq!(all("trip"), ["trip 1.jpg", "trip 2.tar.gz", "trip 3"]);
        assert_eq!(all("trip.JPG"), all("trip"));
        assert_eq!(all("St.Gallen")[0], "St.Gallen 1.jpg");
        assert_eq!(all("v1.2")[0], "v1.2 1.jpg");
        assert!(all(" ").is_empty() && all("..").is_empty());
        let ten: Vec<Own> = (0..10).map(|_| file("a.txt")).collect();
        assert_eq!(given_all("x", &ten)[8].as_deref(), Some("x 09.txt"));
    }

    #[test]
    fn typing_replaces_the_stem() {
        let mut c = card(&["IMG_1.jpg"]);
        assert!(c.wish().is_none());
        typed(&mut c, "cät");
        assert_eq!((c.field.text.as_str(), names(&c, &["IMG_1.jpg"])), ("cät.jpg", vec![Some("cät.jpg".into())]));
        let mut c = card(&["a.txt", "b.txt"]);
        typed(&mut c, "x");
        assert_eq!(names(&c, &["a.txt", "b.txt"]), [Some("x 1.txt".into()), Some("x 2.txt".into())]);
        assert_eq!(names(&c, &["b.txt"]), [Some("x.txt".into())], "only one of them could be saved");
    }

    #[test]
    fn long_names_and_rests() {
        let mut c = card(&[&format!("{}.pdf", "ü".repeat(115))]);
        c.key(Keysym::Home, None, &mods(false, false));
        typed(&mut c, "new ");
        assert!(c.wish().is_some() && c.field.text.starts_with("new üü"));
        let mut c = card(&["Node.gitignore"]);
        c.key(Keysym::BackSpace, None, &mods(false, false));
        assert_eq!((c.field.text.as_str(), names(&c, &["Node.gitignore"])), (".gitignore", vec![None]), "a name was deleted, none given");
        c.key(Keysym::a, None, &mods(true, false));
        typed(&mut c, ".gitignore");
        assert_eq!(names(&c, &["Node.gitignore"]), [Some(".gitignore".into())]);
    }

    #[test]
    fn the_real_name_arrives_later() {
        // untouched: replaced
        let mut c = card(&["download"]);
        c.set_owns(vec![file("report.pdf")]);
        assert_eq!((c.field.text.as_str(), c.field.selection()), ("report.pdf", (0, 6)));
        // touched: only an extension that was guessed wrong changes
        let mut c = card(&["photo.php"]);
        typed(&mut c, "cat");
        assert_eq!(names(&c, &["photo.jpg"]), [Some("cat.jpg".into())]);
        c.set_owns(vec![file("photo.jpg")]);
        assert_eq!((c.field.text.as_str(), c.field.cursor), ("cat.jpg", 3));
        let mut c = card(&["download"]);
        typed(&mut c, "cat");
        assert_eq!(names(&c, &["report.pdf"]), [Some("cat.pdf".into())]);
        c.set_owns(vec![file("report.pdf")]);
        assert_eq!(c.field.text, "cat");
    }

    #[test]
    fn editing() {
        let (none, ctrl, shift) = (mods(false, false), mods(true, false), mods(false, true));
        let mut c = card(&["ab cü.txt"]);
        let mut k = |key, m: &Modifiers| {
            c.key(key, None, m);
            (c.field.text.clone(), c.field.selection())
        };
        assert_eq!(k(Keysym::Right, &none).1, (6, 6));
        assert_eq!(k(Keysym::Left, &none).1, (4, 4));
        assert_eq!(k(Keysym::BackSpace, &none), ("ab ü.txt".into(), (3, 3)));
        assert_eq!(k(Keysym::Delete, &none), ("ab .txt".into(), (3, 3)));
        assert_eq!(k(Keysym::BackSpace, &ctrl), (".txt".into(), (0, 0)));
        assert_eq!(k(Keysym::Left, &none).1, (0, 0));
        assert_eq!(k(Keysym::End, &shift).1, (0, 4));
        assert_eq!(k(Keysym::Delete, &none), (String::new(), (0, 0)));
        assert_eq!(k(Keysym::Delete, &ctrl), (String::new(), (0, 0)));
        assert_eq!(c.key(Keysym::x, Some("x"), &ctrl), Act::Nothing);
        c.paste("../a/b\u{202e}\nc\n");
        assert_eq!(c.field.text, "..ab c");
        c.key(Keysym::a, None, &ctrl);
        c.paste(&"ü".repeat(300));
        assert_eq!(c.field.text.len(), 254);
        assert!(c.field.scroll > 0.0, "the cursor is in sight");
        assert_eq!([c.key(Keysym::Return, None, &none), c.key(Keysym::Escape, None, &none), c.key(Keysym::v, None, &ctrl)], [Act::Take, Act::Cancel, Act::Paste]);
    }
}
