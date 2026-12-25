//! Writing dropped things into a folder without ever overwriting or half-writing anything.

use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// One thing to put into a folder.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A file or folder that already exists on disk.
    Local(PathBuf),
    /// Contents delivered by the source app.
    Bytes { name: String, data: Vec<u8> },
    /// Something to fetch; `name` is a hint used when the server gives none. `picture` is a PNG rendering that the
    /// source app sent along, used if the address does not lead to a picture (login needed, page-internal address).
    Url { url: String, name: Option<String>, picture: Option<Vec<u8>> },
}

/// What happened to an item.
#[derive(Debug, Clone, PartialEq)]
pub enum Saved {
    New(PathBuf),
    /// The very same file, or one with the same name and contents, was already there.
    AlreadyThere(PathBuf),
}

impl Saved {
    pub fn path(&self) -> &Path {
        match self {
            Saved::New(p) | Saved::AlreadyThere(p) => p,
        }
    }
}

const MAX_DOWNLOAD: &str = "4G";

pub fn save(item: &Item, dir: &Path) -> io::Result<Saved> {
    if !dir.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotFound, format!("{} is not a folder", dir.display())));
    }
    match item {
        Item::Local(src) => copy_into(src, dir),
        Item::Bytes { name, data } => {
            let name = clean_name(name);
            if let Some(p) = already(dir, name.as_ref(), |p| same_contents(p, data)) {
                return Ok(Saved::AlreadyThere(p));
            }
            let tmp = Temp::new(dir)?;
            let mut f = tmp.create()?;
            f.write_all(data)?;
            f.sync_all()?;
            drop(f);
            tmp.publish(dir, &name).map(Saved::New)
        }
        Item::Url { url, name, picture } => match (fetch(url, name.as_deref(), picture.is_some(), dir), picture) {
            (Err(_), Some(png)) => {
                let name = name.clone().or_else(|| url_name(url)).unwrap_or_else(|| "picture".into());
                save(&Item::Bytes { name: png_name(&name), data: png.clone() }, dir)
            }
            (result, _) => result,
        },
    }
}

fn copy_into(src: &Path, dir: &Path) -> io::Result<Saved> {
    fs::symlink_metadata(src)?;
    let name = src.file_name().ok_or_else(|| other("cannot copy the root folder"))?;
    let real_dir = dir.canonicalize()?;
    if src.parent().and_then(|p| p.canonicalize().ok()) == Some(real_dir.clone()) {
        return Ok(Saved::AlreadyThere(src.to_path_buf()));
    }
    // Of a link, what it leads to is wanted: a relative one would lead nowhere from here.
    let src = &src.canonicalize().unwrap_or_else(|_| src.to_path_buf());
    let meta = fs::symlink_metadata(src)?;
    if meta.is_dir() && real_dir.starts_with(src) {
        return Err(other("cannot copy a folder into itself"));
    }
    let same = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_file()) && same_file_contents(src, p);
    if meta.is_file() && let Some(p) = already(dir, name, same) {
        return Ok(Saved::AlreadyThere(p));
    }
    let tmp = Temp::new(dir)?;
    copy_tree(src, &tmp.path)?;
    tmp.publish(dir, name).map(Saved::New)
}

/// Copies like `cp -a` for files, folders and symlinks; other node types are refused.
fn copy_tree(src: &Path, dst: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    let kind = meta.file_type();
    if kind.is_symlink() {
        return symlink(fs::read_link(src)?, dst);
    }
    if kind.is_file() {
        // std::fs::copy shares blocks on btrfs and keeps the permission bits.
        fs::copy(src, dst)?;
        let times = fs::FileTimes::new().set_modified(meta.modified()?).set_accessed(meta.accessed()?);
        // Read-only sources give read-only copies, which cannot be opened for writing: the time is a nicety.
        let _ = File::open(dst).and_then(|f| f.set_times(times));
        return Ok(());
    }
    if kind.is_dir() {
        fs::create_dir(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if !(kind.is_file() || kind.is_dir() || kind.is_symlink()) {
                continue; // a socket or pipe of some running program has no contents
            }
            copy_tree(&entry.path(), &dst.join(entry.file_name()))?;
        }
        return fs::set_permissions(dst, meta.permissions());
    }
    Err(other(&format!("{} is not a regular file", src.display())))
}

/// Downloads with curl into a temporary file, then names it after the server's answer.
fn fetch(url: &str, hint: Option<&str>, picture_only: bool, dir: &Path) -> io::Result<Saved> {
    if let Some(rest) = url.strip_prefix("data:") {
        let (mime, data) = decode_data_url(rest).ok_or_else(|| other("unreadable data: address"))?;
        let name = with_extension(hint.unwrap_or("image"), &mime);
        return save(&Item::Bytes { name, data }, dir);
    }
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) || url.contains(['\n', '\r', '\0']) {
        return Err(other("only http and https addresses can be downloaded"));
    }
    let tmp = Temp::new(dir)?;
    let out = Command::new("curl")
        .args(["--silent", "--show-error", "--fail", "--location", "--globoff"])
        .args(["--proto", "=http,https", "--max-redirs", "10", "--connect-timeout", "10"])
        .args(["--speed-limit", "1", "--speed-time", "30", "--max-filesize", MAX_DOWNLOAD])
        .args(["--write-out", "%{content_type}\n%{url_effective}\n%header{content-disposition}\n"])
        .arg("--output")
        .arg(&tmp.path)
        .args(["--url", url])
        .stdin(Stdio::null())
        .output()?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr);
        return Err(other(msg.trim().trim_start_matches("curl: ")));
    }
    if !tmp.path.exists() {
        tmp.create()?; // an empty response leaves no file behind
    }
    let info = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut lines = info.lines();
    let mime = lines.next().unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if picture_only && !mime.starts_with("image/") {
        return Err(other("the address does not lead to a picture"));
    }
    let last_url = lines.next().unwrap_or(url);
    let name = match lines.next().and_then(disposition_name) {
        Some(n) => with_extension(&n, &mime),
        None => {
            let n = url_name(last_url).or_else(|| url_name(url)).or_else(|| hint.map(str::to_owned));
            let n = with_extension(&n.unwrap_or_else(|| "download".into()), &mime);
            // A login page in place of report.pdf must not look like the report.
            if mime == "text/html" && other_type(&n) { format!("{n}.html") } else { n }
        }
    };
    let name = clean_name(&name);
    if let Some(p) = already(dir, name.as_ref(), |p| same_file_contents(&tmp.path, p)) {
        return Ok(Saved::AlreadyThere(p));
    }
    tmp.publish(dir, &name).map(Saved::New)
}

/// A hidden file or folder next to the destination, removed again unless it gets published.
struct Temp {
    path: PathBuf,
}

impl Temp {
    fn new(dir: &Path) -> io::Result<Temp> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!(".anydrop-{}-{n}.part", std::process::id()));
        if fs::symlink_metadata(&path).is_ok() {
            remove(&path)?; // left over from a crashed run with the same pid
        }
        unfinished().push(path.clone());
        Ok(Temp { path })
    }

    fn create(&self) -> io::Result<File> {
        OpenOptions::new().write(true).create_new(true).open(&self.path)
    }

    fn publish(self, dir: &Path, name: impl AsRef<OsStr>) -> io::Result<PathBuf> {
        move_to_free(&self.path, dir, name.as_ref())
    }
}

/// Moves a file or folder to `name`, or to `name (1)`, `name (2)`... if that is taken.
fn move_to_free(from: &Path, dir: &Path, name: &OsStr) -> io::Result<PathBuf> {
    for n in 0..10_000 {
        let target = dir.join(numbered(name, n));
        if target == from {
            return Ok(target);
        }
        match rename_noreplace(from, &target) {
            Ok(()) => return Ok(target),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(other("too many files with this name"))
}

/// Gives something that was just saved the name the user has chosen for it. What was in the folder before the drop
/// belongs to the user: it stays, and a copy gets the name. The same contents under this name are not stored twice.
fn name(saved: &Saved, name: &str) -> io::Result<Saved> {
    let path = saved.path();
    let dir = path.parent().ok_or_else(|| other("the root folder has no name"))?;
    let is_file = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_file());
    let twin = already(dir, name.as_ref(), |p| p != path && is_file(p) && is_file(path) && same_file_contents(path, p));
    match (saved, twin) {
        (Saved::New(_), Some(twin)) => {
            fs::remove_file(path)?;
            Ok(Saved::AlreadyThere(twin))
        }
        (_, Some(twin)) => Ok(Saved::AlreadyThere(twin)),
        (Saved::New(_), None) => move_to_free(path, dir, name.as_ref()).map(Saved::New),
        (Saved::AlreadyThere(_), None) => {
            let tmp = Temp::new(dir)?;
            copy_tree(path, &tmp.path)?;
            tmp.publish(dir, name).map(Saved::New)
        }
    }
}

/// Gives the files of one drop their chosen names, in place. Returns the last thing that went wrong.
pub fn name_all(files: &mut [Saved], names: Vec<Option<String>>) -> Option<io::Error> {
    let mut failed = None;
    for (i, wanted) in names.iter().enumerate().take(files.len()) {
        let Some(wanted) = wanted else { continue };
        // `trip 2, trip 1` as `trip 1, trip 2`: a later file that has this name now gets out of the way.
        let target = files[i].path().with_file_name(wanted);
        let later = (i + 1..files.len()).find(|&j| files[j] == Saved::New(target.clone()));
        if let Some(j) = later
            && let (Some(dir), Some(Some(its))) = (target.parent(), names.get(j))
            && let Ok(p) = move_to_free(&target, dir, its.as_ref())
        {
            files[j] = Saved::New(p);
        }
        match name(&files[i], wanted) {
            Ok(s) => files[i] = s,
            Err(e) => failed = Some(e),
        }
    }
    failed
}

impl Drop for Temp {
    fn drop(&mut self) {
        if fs::symlink_metadata(&self.path).is_ok() {
            let _ = remove(&self.path);
        }
        unfinished().retain(|p| *p != self.path);
    }
}

fn remove(path: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(path)?.is_dir() {
        return fs::remove_file(path);
    }
    fs::remove_dir_all(path).or_else(|_| {
        // Copies of read-only folders are read-only themselves.
        make_writable(path);
        fs::remove_dir_all(path)
    })
}

fn make_writable(dir: &Path) {
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            make_writable(&e.path());
        }
    }
}

/// Removes what a killed daemon left half-saved in this folder.
pub fn sweep(dir: &Path) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name();
        let pid = name.to_str().and_then(|n| n.strip_prefix(".anydrop-")?.strip_suffix(".part")?.split_once('-')).filter(|(_, n)| n.parse::<u64>().is_ok());
        let Some(pid) = pid.and_then(|(p, _)| p.parse::<u32>().ok()) else { continue };
        let alive = fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|c| c.trim_end() == "anydrop");
        if pid != std::process::id() && !alive {
            let _ = remove(&e.path());
        }
    }
}

static UNFINISHED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

fn unfinished() -> std::sync::MutexGuard<'static, Vec<PathBuf>> {
    UNFINISHED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Call before any other thread exists: on SIGTERM and SIGINT, half-saved files go away with the process.
pub fn clean_up_on_exit() {
    // SAFETY: plain libc calls on a local signal set.
    unsafe {
        let mut set = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        std::thread::spawn(move || {
            let mut sig = 0;
            libc::sigwait(&set, &mut sig);
            remove_unfinished();
            crate::hook::undo();
            libc::_exit(0);
        });
    }
}

pub fn remove_unfinished() {
    for p in unfinished().iter() {
        let _ = remove(p);
    }
}

/// Atomic rename that fails instead of replacing an existing file.
fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    let c = |p: &Path| CString::new(p.as_os_str().as_bytes()).map_err(|_| other("file name contains a NUL byte"));
    let (f, t) = (c(from)?, c(to)?);
    let r = unsafe { libc::renameat2(libc::AT_FDCWD, f.as_ptr(), libc::AT_FDCWD, t.as_ptr(), libc::RENAME_NOREPLACE) };
    if r == 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    match e.raw_os_error() {
        // Some file systems (NFS, a few FUSE ones) do not know the flag. A hard link has the same guarantee.
        Some(libc::EINVAL) | Some(libc::ENOSYS) => {
            if fs::symlink_metadata(to).is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            match fs::hard_link(from, to) {
                Ok(()) => fs::remove_file(from),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
                Err(_) => fs::rename(from, to),
            }
        }
        _ => Err(e),
    }
}

/// The file that an earlier drop of the same thing left here, under its own or a numbered name.
fn already(dir: &Path, name: &OsStr, same: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    (0..).map(|n| dir.join(numbered(name, n))).take_while(|p| p.symlink_metadata().is_ok()).find(|p| same(p))
}

/// `photo.tar.gz`, 2 -> `photo (2).tar.gz`
fn numbered(name: &OsStr, n: u32) -> OsString {
    if n == 0 {
        return name.to_owned();
    }
    let b = name.as_bytes();
    let split = stem_len(b);
    let mut out = OsStr::from_bytes(&b[..split]).to_owned();
    out.push(format!(" ({n})"));
    out.push(OsStr::from_bytes(&b[split..]));
    out
}

/// Where the extension begins: 5 for both `photo.jpg` and `photo.tar.gz`.
pub fn stem_len(b: &[u8]) -> usize {
    match b.iter().rposition(|&c| c == b'.').filter(|&i| i > 0) {
        Some(i) if b[..i].ends_with(b".tar") && i > 4 => i - 4,
        Some(i) => i,
        None => b.len(),
    }
}

/// Makes a name from the web safe to put into a folder: no path parts, no hidden files, no option look-alikes.
pub fn clean_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).find(|s| !s.trim().is_empty()).unwrap_or("");
    let s: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .collect();
    let s = s.trim().trim_start_matches(['.', '-', ' ']).trim_end_matches([' ', '.']);
    let s = if s.is_empty() { "download" } else { s };
    if s.len() <= 200 {
        return s.to_owned();
    }
    // Keep the extension when shortening (file names are limited to 255 bytes).
    let ext = s.rfind('.').filter(|&i| s.len() - i <= 16).map_or("", |i| &s[i..]);
    let mut end = 200 - ext.len();
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{ext}", s[..end].trim_end())
}

const TYPES: &[(&str, &[&str])] = &[
    ("image/png", &["png"]),
    ("image/jpeg", &["jpg", "jpeg", "jpe", "jfif"]),
    ("image/gif", &["gif"]),
    ("image/webp", &["webp"]),
    ("image/avif", &["avif"]),
    ("image/svg+xml", &["svg"]),
    ("image/bmp", &["bmp"]),
    ("image/tiff", &["tif", "tiff"]),
    ("image/x-icon", &["ico"]),
    ("image/vnd.microsoft.icon", &["ico"]),
    ("application/pdf", &["pdf"]),
    ("application/zip", &["zip"]),
    ("application/json", &["json"]),
    ("text/html", &["html", "htm", "xhtml", "php", "asp", "aspx"]),
    ("text/plain", &["txt"]),
    ("text/csv", &["csv"]),
    ("video/mp4", &["mp4", "m4v"]),
    ("video/webm", &["webm"]),
    ("audio/mpeg", &["mp3"]),
];

/// Whether the name has the extension of something that is not a web page.
fn other_type(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    ext.is_some_and(|e| TYPES.iter().any(|(m, x)| *m != "text/html" && x.contains(&e.as_str())))
}

/// Adds the usual extension when the name has none. For images a wrong one is replaced too
/// (`photo.php` that is really a JPEG); text types keep whatever name they came with.
pub fn with_extension(name: &str, mime: &str) -> String {
    let Some((_, exts)) = TYPES.iter().find(|(m, _)| *m == mime) else { return name.to_owned() };
    let ext = name.rfind('.').filter(|&i| i > 0).map(|i| name[i + 1..].to_ascii_lowercase());
    match ext {
        Some(e) if exts.contains(&e.as_str()) => name.to_owned(),
        Some(e) if !mime.starts_with("image/") && (1..=5).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric()) && e.chars().any(|c| c.is_ascii_alphabetic()) => {
            name.to_owned()
        }
        _ => format!("{name}.{}", exts[0]),
    }
}

/// `photo.jpg` -> `photo.png`, for a picture that arrived as PNG whatever it was before
fn png_name(name: &str) -> String {
    let known = |e: &str| TYPES.iter().any(|(m, x)| m.starts_with("image/") && x.contains(&e.to_ascii_lowercase().as_str()));
    match name.rsplit_once('.') {
        Some((stem, ext)) if known(ext) && !stem.is_empty() => format!("{stem}.png"),
        _ => format!("{name}.png"),
    }
}

/// Last path segment of an address, percent-decoded.
pub fn url_name(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let path = rest.split(['?', '#']).next()?.split_once('/')?.1;
    let name = percent_decode(path.rsplit('/').next()?);
    let name = String::from_utf8_lossy(&name).into_owned();
    (!name.trim().is_empty()).then_some(name)
}

/// File name from a Content-Disposition header; the `filename*=` form wins.
fn disposition_name(header: &str) -> Option<String> {
    let mut plain = None;
    for part in split_quoted(header, ';') {
        let Some((key, value)) = part.split_once('=') else { continue };
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "filename*" => {
                let mut it = value.trim_matches('"').splitn(3, '\'');
                let charset = it.next()?.to_ascii_lowercase();
                let raw = percent_decode(it.nth(1)?);
                let name = if charset == "iso-8859-1" {
                    raw.iter().map(|&b| b as char).collect()
                } else {
                    String::from_utf8_lossy(&raw).into_owned()
                };
                if !name.is_empty() {
                    return Some(name);
                }
            }
            "filename" => {
                let v = value.trim_matches('"').replace("\\\"", "\"");
                // Not allowed here, but some servers do encode it.
                plain = Some(String::from_utf8(percent_decode(&v)).unwrap_or(v));
            }
            _ => {}
        }
    }
    plain.filter(|n| !n.trim().is_empty())
}

fn split_quoted(s: &str, sep: char) -> Vec<&str> {
    let (mut out, mut start, mut quoted, mut escaped) = (vec![], 0, false, false);
    for (i, c) in s.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            c if c == sep && !quoted => {
                out.push(&s[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

pub fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        if b[i] == b'%' && i + 2 < b.len() && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
            out.push(h << 4 | l);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

/// `image/png;base64,....` (without the `data:`) -> type and bytes
fn decode_data_url(rest: &str) -> Option<(String, Vec<u8>)> {
    let (head, body) = rest.split_once(',')?;
    let mime = head.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let mime = if mime.is_empty() { "text/plain".to_owned() } else { mime };
    let raw = percent_decode(body);
    if !head.split(';').any(|p| p.trim().eq_ignore_ascii_case("base64")) {
        return Some((mime, raw));
    }
    let (mut out, mut acc, mut bits) = (Vec::with_capacity(raw.len() * 3 / 4), 0u32, 0);
    for c in raw {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            c if c.is_ascii_whitespace() => continue,
            _ => return None,
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some((mime, out))
}

fn same_contents(path: &Path, data: &[u8]) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() == data.len() as u64)
        && fs::read(path).is_ok_and(|d| d == data)
}

fn same_file_contents(a: &Path, b: &Path) -> bool {
    let (Ok(ma), Ok(mb)) = (fs::metadata(a), fs::metadata(b)) else { return false };
    if !ma.is_file() || !mb.is_file() || ma.len() != mb.len() {
        return false;
    }
    if (ma.dev(), ma.ino()) == (mb.dev(), mb.ino()) {
        return true;
    }
    let (Ok(mut fa), Ok(mut fb)) = (File::open(a), File::open(b)) else { return false };
    let (mut ba, mut bb) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    loop {
        let Ok(n) = fa.read(&mut ba) else { return false };
        if n == 0 {
            return true;
        }
        if fb.read_exact(&mut bb[..n]).is_err() || ba[..n] != bb[..n] {
            return false;
        }
    }
}

fn other(msg: &str) -> io::Error {
    io::Error::other(msg.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};

    struct Dir(PathBuf);
    impl Dir {
        fn new(tag: &str) -> Dir {
            let p = std::env::temp_dir().join(format!("anydrop-test-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Dir(p)
        }
        fn names(&self) -> Vec<String> {
            let mut v: Vec<_> = fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            v.sort();
            v
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn bytes(name: &str, data: &[u8]) -> Item {
        Item::Bytes { name: name.into(), data: data.into() }
    }

    fn link(url: &str) -> Item {
        Item::Url { url: url.into(), name: None, picture: None }
    }

    #[test]
    fn never_overwrites() {
        let d = Dir::new("over");
        fs::write(d.0.join("a.txt"), "mine").unwrap();
        let s = save(&bytes("a.txt", b"theirs"), &d.0).unwrap();
        assert_eq!(s, Saved::New(d.0.join("a (1).txt")));
        assert_eq!(save(&bytes("a.txt", b"third"), &d.0).unwrap(), Saved::New(d.0.join("a (2).txt")));
        assert_eq!(fs::read(d.0.join("a.txt")).unwrap(), b"mine");
        assert_eq!(save(&bytes("a.txt", b"mine"), &d.0).unwrap(), Saved::AlreadyThere(d.0.join("a.txt")));
        // a repeated drop is recognised under the numbered name too
        assert_eq!(save(&bytes("a.txt", b"third"), &d.0).unwrap(), Saved::AlreadyThere(d.0.join("a (2).txt")));
        assert_eq!(d.names(), ["a (1).txt", "a (2).txt", "a.txt"]);
    }

    #[test]
    fn a_dangling_symlink_is_not_written_through() {
        let d = Dir::new("link");
        symlink("/nonexistent/target", d.0.join("x")).unwrap();
        assert_eq!(save(&bytes("x", b"1"), &d.0).unwrap(), Saved::New(d.0.join("x (1)")));
    }

    #[test]
    fn parallel_drops_of_one_name_all_survive() {
        let d = Dir::new("par");
        std::thread::scope(|s| {
            for i in 0..16u8 {
                let dir = &d.0;
                s.spawn(move || save(&bytes("n.bin", &[i; 100]), dir).unwrap());
            }
        });
        let mut firsts: Vec<u8> = d.names().iter().map(|n| fs::read(d.0.join(n)).unwrap()[0]).collect();
        firsts.sort();
        assert_eq!(firsts, (0..16).collect::<Vec<u8>>());
    }

    #[test]
    fn copies_files_and_folders() {
        let (a, b) = (Dir::new("src"), Dir::new("dst"));
        fs::create_dir_all(a.0.join("proj/sub")).unwrap();
        fs::write(a.0.join("proj/sub/run.sh"), "#!/bin/sh").unwrap();
        fs::set_permissions(a.0.join("proj/sub/run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        symlink("sub/run.sh", a.0.join("proj/link")).unwrap();
        let s = save(&Item::Local(a.0.join("proj")), &b.0).unwrap();
        assert_eq!(s, Saved::New(b.0.join("proj")));
        assert_eq!(fs::metadata(b.0.join("proj/sub/run.sh")).unwrap().mode() & 0o777, 0o755);
        assert_eq!(fs::read_link(b.0.join("proj/link")).unwrap(), Path::new("sub/run.sh"));
        assert_eq!(save(&Item::Local(a.0.join("proj")), &b.0).unwrap(), Saved::New(b.0.join("proj (1)")));
        assert!(a.0.join("proj/sub/run.sh").exists());
    }

    #[test]
    fn dropping_into_its_own_folder_changes_nothing() {
        let d = Dir::new("own");
        fs::write(d.0.join("a"), "1").unwrap();
        fs::create_dir(d.0.join("f")).unwrap();
        assert_eq!(save(&Item::Local(d.0.join("a")), &d.0).unwrap(), Saved::AlreadyThere(d.0.join("a")));
        assert!(save(&Item::Local(d.0.join("f")), &d.0.join("f")).is_err());
        assert_eq!(d.names(), ["a", "f"]);
        assert!(fs::read_dir(d.0.join("f")).unwrap().next().is_none());
    }

    #[test]
    fn failures_leave_nothing_behind() {
        let d = Dir::new("fail");
        assert!(save(&Item::Local("/nonexistent/x".into()), &d.0).is_err());
        assert!(save(&Item::Local("/dev/null".into()), &d.0).is_err());
        assert!(save(&link("file:///etc/passwd"), &d.0).is_err());
        assert!(save(&link("http://127.0.0.1:1/x"), &d.0).is_err());
        assert!(save(&bytes("a", b""), &d.0.join("gone")).is_err());
        assert!(d.names().is_empty(), "{:?}", d.names());
    }

    #[test]
    fn names_from_the_web_are_harmless() {
        for (raw, clean) in [
            ("../../.ssh/authorized_keys", "authorized_keys"),
            (".bashrc", "bashrc"),
            ("-rf", "rf"),
            ("a\nb\u{202e}gpj.exe", "abgpj.exe"),
            ("C:\\x\\y.png", "y.png"),
            ("  ", "download"),
            ("..", "download"),
            ("Übersicht 2026 (final).pdf", "Übersicht 2026 (final).pdf"),
        ] {
            assert_eq!(clean_name(raw), clean, "{raw:?}");
        }
        let long = clean_name(&format!("{}.jpeg", "ü".repeat(300)));
        assert!(long.len() <= 200 && long.ends_with("ü.jpeg"));
    }

    #[test]
    fn extensions() {
        assert_eq!(with_extension("cat", "image/png"), "cat.png");
        assert_eq!(with_extension("cat.JPEG", "image/jpeg"), "cat.JPEG");
        assert_eq!(with_extension("image.php", "image/webp"), "image.php.webp");
        assert_eq!(with_extension("notes.md", "text/plain"), "notes.md");
        assert_eq!(with_extension("v1.2 release", "application/pdf"), "v1.2 release.pdf");
        assert_eq!(with_extension("blob", "application/octet-stream"), "blob");
        assert_eq!(numbered(OsStr::new("a.tar.gz"), 3), "a (3).tar.gz");
        assert_eq!(numbered(OsStr::new("Makefile"), 1), "Makefile (1)");
        assert_eq!(numbered(OsStr::new(".env"), 1), ".env (1)");
    }

    #[test]
    fn header_and_address_names() {
        assert_eq!(disposition_name(r#"attachment; filename="a;b.pdf""#).as_deref(), Some("a;b.pdf"));
        assert_eq!(disposition_name("inline; filename=x.txt; filename*=UTF-8''%C3%BCber.txt").as_deref(), Some("über.txt"));
        assert_eq!(disposition_name("inline"), None);
        assert_eq!(url_name("https://h/a/b%20c.png?x=1#y").as_deref(), Some("b c.png"));
        assert_eq!(url_name("https://h/"), None);
        assert_eq!(url_name("https://h"), None);
        assert_eq!(percent_decode("100%"), b"100%");
        assert_eq!(percent_decode("%4"), b"%4");
    }

    #[test]
    fn data_addresses() {
        let d = Dir::new("data");
        let s = save(&link("data:image/png;base64,iVBORw0KGgo="), &d.0).unwrap();
        assert_eq!(s, Saved::New(d.0.join("image.png")));
        assert_eq!(fs::read(s.path()).unwrap(), b"\x89PNG\r\n\x1a\n");
    }

    /// Answers each connection with the next canned response.
    fn serve(responses: Vec<String>) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for r in responses {
                let (mut s, _) = l.accept().unwrap();
                let mut rd = BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                while rd.read_line(&mut line).unwrap() > 2 {
                    line.clear();
                }
                s.write_all(r.as_bytes()).unwrap();
            }
        });
        addr
    }

    #[test]
    fn downloads_get_the_right_name() {
        let d = Dir::new("dl");
        let ok = |h: &str, b: &str| format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n{h}\r\n{b}", b.len());
        let base = serve(vec![
            ok("Content-Type: image/png\r\n", "png!"),
            ok("Content-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"Bericht 1.pdf\"\r\n", "pdf!"),
            ok("Content-Type: image/jpeg\r\n", ""),
            "HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 4\r\n\r\ngone".into(),
        ]);
        let get = |p: &str| save(&link(&format!("{base}{p}")), &d.0);
        assert_eq!(get("/img/cat?w=5").unwrap(), Saved::New(d.0.join("cat.png")));
        assert_eq!(get("/dl?id=1").unwrap(), Saved::New(d.0.join("Bericht 1.pdf")));
        assert_eq!(get("/empty.jpg").unwrap(), Saved::New(d.0.join("empty.jpg")));
        assert!(get("/nope.png").unwrap_err().to_string().contains("404"));
        assert_eq!(d.names(), ["Bericht 1.pdf", "cat.png", "empty.jpg"]);
    }

    #[test]
    fn downloads_keep_their_bytes_and_get_honest_names() {
        let d = Dir::new("honest");
        let answer = |head: &str, body: &str| format!("HTTP/1.1 200 OK\r\nConnection: close\r\n{head}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        let base = serve(vec![
            answer("Content-Type: application/x-gzip\r\nContent-Encoding: gzip", "not unpacked"),
            answer("Content-Type: text/html", "log in"),
            answer("Content-Type: text/html\r\nContent-Disposition: attachment; filename=\"b%20c.pdf\"", "%PDF"),
            answer("Content-Type: application/pdf", "%PDF"),
        ]);
        for (path, name) in [("/p.tar.gz", "p.tar.gz"), ("/report.pdf", "report.pdf.html"), ("/get", "b c.pdf"), ("/2101.12345", "2101.12345.pdf")] {
            assert_eq!(save(&link(&format!("{base}{path}")), &d.0).unwrap(), Saved::New(d.0.join(name)));
        }
        assert_eq!(fs::read(d.0.join("p.tar.gz")).unwrap(), b"not unpacked");
        assert_eq!(disposition_name("attachment; filename*=\"UTF-8''b%20c.pdf\"").as_deref(), Some("b c.pdf"));
    }

    #[test]
    fn links_sockets_and_read_only_folders() {
        let (from, to) = (Dir::new("odd-from"), Dir::new("odd-to"));
        fs::write(from.0.join("real.log"), "log").unwrap();
        symlink("real.log", from.0.join("latest.log")).unwrap();
        let s = save(&Item::Local(from.0.join("latest.log")), &to.0).unwrap();
        assert_eq!((s.path().to_owned(), fs::read(s.path()).unwrap()), (to.0.join("latest.log"), b"log".to_vec()));
        assert!(!fs::symlink_metadata(s.path()).unwrap().is_symlink());

        let proj = from.0.join("proj");
        fs::create_dir_all(proj.join("mod")).unwrap();
        fs::write(proj.join("mod/x"), "x").unwrap();
        fs::set_permissions(proj.join("mod"), fs::Permissions::from_mode(0o555)).unwrap();
        let _sock = std::os::unix::net::UnixListener::bind(proj.join("s")).unwrap();
        save(&Item::Local(proj.clone()), &to.0).unwrap();
        assert!(to.0.join("proj/mod/x").exists() && !to.0.join("proj/s").exists());

        // an unreadable file makes the copy fail: nothing may stay behind, not even the read-only part
        fs::write(proj.join("zz"), "secret").unwrap();
        fs::set_permissions(proj.join("zz"), fs::Permissions::from_mode(0)).unwrap();
        fs::remove_file(to.0.join("latest.log")).unwrap();
        assert!(save(&Item::Local(proj.clone()), &to.0).is_err());
        assert_eq!(to.names(), ["proj"]);

        // leftovers of a killed daemon go, those of a running save stay
        fs::write(to.0.join(".anydrop-999999999-0.part"), "").unwrap();
        fs::write(to.0.join(format!(".anydrop-{}-77777.part", std::process::id())), "").unwrap();
        sweep(&to.0);
        assert_eq!(to.names().len(), 2);
        for d in [proj.join("mod"), to.0.join("proj/mod")] {
            fs::set_permissions(d, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn a_login_page_is_not_mistaken_for_the_picture() {
        let d = Dir::new("login");
        let page = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/html\r\nContent-Length: 5\r\n\r\nlogin";
        let real = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: image/jpeg\r\nContent-Length: 4\r\n\r\njpg!";
        let base = serve(vec![page.into(), real.into()]);
        let get = |url: String| save(&Item::Url { url, name: Some("holiday.jpg".into()), picture: Some(b"png!".to_vec()) }, &d.0);
        let s = get(format!("{base}/p/holiday.jpg")).unwrap();
        assert_eq!((s.path().to_owned(), fs::read(s.path()).unwrap()), (d.0.join("holiday.png"), b"png!".to_vec()));
        let s = get(format!("{base}/p/holiday.jpg")).unwrap();
        assert_eq!((s.path().to_owned(), fs::read(s.path()).unwrap()), (d.0.join("holiday.jpg"), b"jpg!".to_vec()));
        let s = get("blob:http://h/123".into()).unwrap();
        assert_eq!(s, Saved::AlreadyThere(d.0.join("holiday.png")));
        assert_eq!(d.names(), ["holiday.jpg", "holiday.png"]);
    }

    #[test]
    fn a_chosen_name_replaces_nothing() {
        let d = Dir::new("chosen");
        let bytes = |n: &str, data: &[u8]| save(&Item::Bytes { name: n.into(), data: data.into() }, &d.0).unwrap();
        let new = bytes("IMG_1.jpg", b"new");
        let at = |n: &str| Saved::New(d.0.join(n));
        assert_eq!(name(&new, "cat.jpg").unwrap(), at("cat.jpg"));
        assert_eq!(d.names(), ["cat.jpg"]);
        // taken: numbered, and the other file is untouched
        let other = bytes("IMG_2.jpg", b"other");
        assert_eq!(name(&other, "cat.jpg").unwrap(), at("cat (1).jpg"));
        assert_eq!(fs::read(d.0.join("cat.jpg")).unwrap(), b"new");
        // it has the first free name already
        assert_eq!(name(&at("cat (1).jpg"), "cat.jpg").unwrap(), at("cat (1).jpg"));
        // there before the drop: copied, not renamed
        let old = bytes("cat.jpg", b"new");
        assert!(matches!(old, Saved::AlreadyThere(_)));
        assert_eq!(name(&old, "dog.jpg").unwrap(), at("dog.jpg"));
        assert_eq!(d.names(), ["cat (1).jpg", "cat.jpg", "dog.jpg"]);
        // the same file under the same chosen name again
        let again = bytes("IMG_1.jpg", b"new");
        assert_eq!(name(&again, "cat.jpg").unwrap(), old);
        assert_eq!(name(&old, "dog.jpg").unwrap(), Saved::AlreadyThere(d.0.join("dog.jpg")));
        assert_eq!(d.names(), ["cat (1).jpg", "cat.jpg", "dog.jpg"]);
        assert!(name(&at("gone"), "x").is_err());
        assert!(name(&old, &"x".repeat(300)).is_err());
        assert_eq!(d.names().len(), 3, "nothing half-done stays");
    }

    #[test]
    fn numbers_go_to_the_right_files() {
        let d = Dir::new("order");
        let bytes = |n: &str| save(&Item::Bytes { name: n.into(), data: n.into() }, &d.0).unwrap();
        let mut files = vec![bytes("trip 2.jpg"), bytes("trip 3.jpg"), bytes("trip 1.jpg")];
        assert!(name_all(&mut files, (1..4).map(|n| Some(format!("trip {n}.jpg"))).collect()).is_none());
        assert_eq!(d.names(), ["trip 1.jpg", "trip 2.jpg", "trip 3.jpg"]);
        let inside: Vec<String> = files.iter().map(|f| fs::read_to_string(f.path()).unwrap()).collect();
        assert_eq!(inside, ["trip 2.jpg", "trip 3.jpg", "trip 1.jpg"]);
        assert_eq!(files[0].path(), d.0.join("trip 1.jpg"));
    }
}
