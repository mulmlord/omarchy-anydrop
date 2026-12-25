//! Paths as people read them, folder listings, and the data of our own drags.

use crate::name::Own;
use crate::store::{Item, Saved, clean_name, url_name};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const DRAG_TYPES: [&str; 4] = ["text/uri-list", "text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];
const MAX_LISTED: usize = 5000;

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

pub fn tilde(p: &Path) -> String {
    match p.strip_prefix(home()) {
        Ok(r) if r.as_os_str().is_empty() => "~".into(),
        Ok(r) => format!("~/{}", r.display()),
        Err(_) => p.display().to_string(),
    }
}

pub fn downloads() -> PathBuf {
    let conf = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".config"));
    let named = std::fs::read_to_string(conf.join("user-dirs.dirs")).ok().and_then(|t| {
        let v = t.lines().find_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR="))?.trim_matches('"').to_owned();
        Some(match v.strip_prefix("$HOME") {
            Some(r) => home().join(r.trim_start_matches('/')),
            None => PathBuf::from(v),
        })
    });
    named.into_iter().chain([home().join("Downloads")]).find(|d| d.is_dir()).unwrap_or_else(home)
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub info: String,
    pub is_dir: bool,
}

impl Entry {
    pub fn new(path: PathBuf) -> Entry {
        let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        let meta = path.metadata().or_else(|_| path.symlink_metadata()).ok();
        let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
        let info = meta.map_or("gone".into(), |m| {
            let when = m.modified().ok().and_then(|t| SystemTime::now().duration_since(t).ok()).map_or(0, |d| d.as_secs());
            if is_dir { age(when) } else { format!("{}  {}", size(m.len()), age(when)) }
        });
        Entry { path, name, info, is_dir }
    }
}

fn size(n: u64) -> String {
    let (mut v, mut unit) = (n as f64, "B");
    for u in ["kB", "MB", "GB", "TB"] {
        if v < 999.5 {
            break;
        }
        v /= 1000.0;
        unit = u;
    }
    if unit == "B" || v >= 9.95 { format!("{v:.0} {unit}") } else { format!("{v:.1} {unit}") }
}

fn age(secs: u64) -> String {
    match secs {
        0..60 => "now".into(),
        60..3600 => format!("{} min", secs / 60),
        3600..86400 => format!("{} h", secs / 3600),
        86400..31536000 => format!("{} d", secs / 86400),
        _ => format!("{} y", secs / 31536000),
    }
}

/// The files of a folder, last changed first.
pub fn list(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut v: Vec<(SystemTime, PathBuf)> = rd
        .flatten()
        .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH), e.path()))
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    v.truncate(MAX_LISTED);
    v.into_iter().map(|(_, p)| p).collect()
}

/// The file a piece of selected terminal text names, if there is one.
pub fn resolve(text: &str, dir: &Path) -> Option<PathBuf> {
    let t = text.trim();
    if t.is_empty() || t.contains('\n') || t.len() > 1000 {
        return None;
    }
    let mut tries = vec![t];
    let bare = t.trim_end_matches(['.', ',', ';', ':', '!', '?']).trim_matches(['\'', '"', '`', '(', ')', '[', ']', '<', '>']);
    tries.push(bare);
    // `ls -F` marks, and `file:12:3` from compilers and grep
    tries.push(bare.trim_end_matches(['*', '@', '|', '=']));
    tries.push(bare.split(':').next().unwrap_or(""));
    let whole = tries.into_iter().filter(|s| !s.is_empty() && !matches!(*s, "." | ".." | "/" | "~")).find_map(|s| {
        if let Some(p) = crate::offer::file_uri(s) {
            return p.exists().then_some(p);
        }
        let p = match s.strip_prefix("~/") {
            Some(r) => home().join(r),
            None => dir.join(s),
        };
        p.symlink_metadata().is_ok().then_some(p)
    });
    whole.or_else(|| by_part(bare, dir))
}

/// The message without Rust's "(os error 2)".
pub fn plain(e: &std::io::Error) -> String {
    let s = e.to_string();
    s.split(" (os error").next().unwrap_or(&s).to_owned()
}

/// Mail attachments and such: Mozilla's temporary copies are deleted again after a few minutes.
pub fn vanishes(p: &Path) -> bool {
    let folder = p.parent().and_then(|d| d.file_name()).and_then(|n| n.to_str());
    folder.is_some_and(|n| n == "dnd_file" || n.starts_with("dnd_file-"))
}

/// A double click selects only a part of `My File (1).pdf`. That part finds the file if it fits no other one.
fn by_part(part: &str, dir: &Path) -> Option<PathBuf> {
    // foot's default word-delimiters
    const DELIMITERS: [char; 15] = [' ', ',', '│', '`', '|', ':', '"', '\'', '(', ')', '[', ']', '{', '}', '<'];
    if part.chars().count() < 3 || part.contains(DELIMITERS) {
        return None;
    }
    let mut hits = std::fs::read_dir(dir).ok()?.flatten().take(MAX_LISTED).filter(|e| {
        e.file_name().to_str().is_some_and(|n| n.contains(DELIMITERS) && n.split(DELIMITERS).any(|w| w == part))
    });
    hits.next().filter(|_| hits.next().is_none()).map(|e| e.path())
}

pub fn drag_data(mime: &str, paths: &[PathBuf]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, p) in paths.iter().enumerate() {
        let b = p.as_os_str().as_bytes();
        if mime == "text/uri-list" {
            out.extend(b"file://");
            for &c in b {
                if c.is_ascii_alphanumeric() || b"/-._~".contains(&c) {
                    out.push(c);
                } else {
                    out.extend(format!("%{c:02X}").bytes());
                }
            }
            out.extend(b"\r\n");
        } else {
            if i > 0 {
                out.push(b'\n');
            }
            out.extend(b);
        }
    }
    out
}

/// Width of a label in the 13 px monospace font, with room around it.
pub fn icon_width(text: &str) -> i32 {
    (text.chars().count() as i32 * 8 + 26).clamp(60, 340)
}

pub fn count_label(paths: &[PathBuf]) -> String {
    match paths {
        [p] => p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()),
        _ => format!("{} files", paths.len()),
    }
}

pub fn item_name(i: &Item) -> String {
    match i {
        Item::Local(p) => count_label(std::slice::from_ref(p)),
        Item::Bytes { name, .. } => name.clone(),
        Item::Url { name: Some(name), picture: Some(_), .. } => name.clone(),
        Item::Url { url, .. } if url.starts_with("data:") => "picture".into(),
        Item::Url { url, .. } => url_name(url).unwrap_or_else(|| url.clone()),
    }
}

/// What an item will most likely be called once it is saved; for a download the server has the last word.
pub fn expected(i: &Item) -> Own {
    let name = match i {
        Item::Local(p) => return Own::of(p),
        Item::Bytes { name, .. } => clean_name(name),
        Item::Url { url, name, .. } => clean_name(&url_name(url).or_else(|| name.clone()).unwrap_or_default()),
    };
    Own { name, is_dir: false }
}

pub fn describe(items: &[Item]) -> String {
    match items {
        [i] => item_name(i),
        _ => format!("{} files", items.len()),
    }
}

pub fn summary(saved: &[Saved], errors: &[String]) -> String {
    let new: Vec<PathBuf> = saved.iter().filter(|s| matches!(s, Saved::New(_))).map(|s| s.path().into()).collect();
    let old: Vec<PathBuf> = saved.iter().filter(|s| matches!(s, Saved::AlreadyThere(_))).map(|s| s.path().into()).collect();
    if let Some(e) = errors.first() {
        let more = if errors.len() > 1 { format!(" (and {} more)", errors.len() - 1) } else { String::new() };
        let got = if new.is_empty() { String::new() } else { format!("Saved {}, but ", count_label(&new)) };
        return format!("{got}{}: {e}{more}", if got.is_empty() { "Not saved" } else { "not" });
    }
    match (new.len(), old.len()) {
        (0, 1) => format!("{} is already here", count_label(&old)),
        (0, n) => format!("All {n} files are already here"),
        (_, 0) => format!("Saved {}", count_label(&new)),
        (_, n) => format!("Saved {}, {n} already here", count_label(&new)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_text_names_files() {
        let d = std::env::temp_dir().join(format!("anydrop-resolve-{}", std::process::id()));
        std::fs::create_dir_all(d.join("src")).unwrap();
        for f in ["a.txt", "My File (1).pdf", "src/main.rs", "run.sh"] {
            std::fs::write(d.join(f), "").unwrap();
        }
        let r = |t: &str| resolve(t, &d).map(|p| p.strip_prefix(&d).unwrap().to_str().unwrap().to_owned());
        for (text, want) in [
            ("a.txt", Some("a.txt")),
            ("  a.txt \n", Some("a.txt")),
            ("'My File (1).pdf'", Some("My File (1).pdf")),
            ("My File (1).pdf", Some("My File (1).pdf")),
            ("src/main.rs:12:5:", Some("src/main.rs")),
            ("run.sh*", Some("run.sh")),
            ("src/", Some("src/")),
            ("(a.txt).", Some("a.txt")),
            ("File", Some("My File (1).pdf")),
            (".pdf", Some("My File (1).pdf")),
            ("missing.txt", None),
            ("a.txt\nrun.sh", None),
            (".", None),
            ("", None),
        ] {
            assert_eq!(r(text).as_deref().map(|s| s.trim_end_matches('/')), want.map(|s| s.trim_end_matches('/')), "{text:?}");
        }
        let uri = format!("file://{}", d.join("a.txt").display());
        assert_eq!(resolve(&uri, Path::new("/")), Some(d.join("a.txt")));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn drag_data_survives_the_round_trip() {
        let paths = vec![PathBuf::from("/a b/ü#%.txt"), PathBuf::from("/x\ny")];
        let uris = drag_data("text/uri-list", &paths);
        assert_eq!(uris, b"file:///a%20b/%C3%BC%23%25.txt\r\nfile:///x%0Ay\r\n");
        let back: Vec<_> = String::from_utf8(uris).unwrap().lines().map(|l| crate::offer::file_uri(l).unwrap()).collect();
        assert_eq!(back, paths);
        assert_eq!(drag_data("text/plain", &paths[..1]), "/a b/ü#%.txt".as_bytes());
    }

    #[test]
    fn numbers_and_summaries() {
        assert_eq!([size(0), size(999), size(1000), size(48_397), size(1_250_000)], ["0 B", "999 B", "1.0 kB", "48 kB", "1.2 MB"].map(String::from));
        assert_eq!([age(5), age(150), age(90_000)], ["now", "2 min", "1 d"].map(String::from));
        let (n, o) = (Saved::New("/x/a".into()), Saved::AlreadyThere("/x/b".into()));
        assert_eq!(summary(&[n.clone()], &[]), "Saved a");
        assert_eq!(summary(&[o.clone()], &[]), "b is already here");
        assert_eq!(summary(&[n.clone(), n.clone(), o], &[]), "Saved 2 files, 1 already here");
        assert_eq!(summary(&[], &["c: disk full".into()]), "Not saved: c: disk full");
        assert_eq!(summary(&[n], &["c: disk full".into(), "d".into()]), "Saved a, but not: c: disk full (and 1 more)");
    }
}
