//! What a drag carries, judged by its list of types, and how to turn its data into files.
//! The formats were measured, see docs/research/offers.md.

use crate::store::{Item, percent_decode, url_name, with_extension};
use smithay_client_toolkit::data_device_manager::ReadPipe;
use std::ffi::OsString;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::time::Duration;

pub const URI_LIST: &str = "text/uri-list";
const MOZ_URL: &str = "text/x-moz-url";
/// Firefox and Thunderbird: address and file name (both UTF-16) of a file the source could write.
const PROMISE_URL: &str = "application/x-moz-file-promise-url";
const PROMISE_NAME: &str = "application/x-moz-file-promise-dest-filename";
/// Chrome's file contents: `application/octet-stream;name="photo.jpg"`
const CONTENT: &str = "application/octet-stream;name=";
/// A source that sends nothing for this long is given up.
pub const STALLED: Duration = Duration::from_secs(3);
/// Mail programs may have to fetch an attachment first.
pub const PATIENT: Duration = Duration::from_secs(120);
const MAX_BYTES: usize = 1 << 30;

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// Files on disk (file manager, download list, attachments, our own cards).
    Files,
    /// The source delivers the contents of one file.
    Content { mime: String, name: String },
    /// A picture without a file name.
    Image(String),
    /// Mozilla's picture or attachment: an address, a name, and for pictures a re-encoded PNG.
    Promise { png: bool },
    /// A link; whatever it points to gets downloaded.
    Link,
    /// Nothing but text: the terminal pastes it as always.
    Text,
    /// Browser tabs and other things that are private to the source app.
    Ignore,
}

pub struct Payload {
    pub mime: String,
    pub data: Vec<u8>,
}

pub fn classify(mimes: &[String]) -> Kind {
    let has = |m: &str| mimes.iter().any(|x| x == m);
    if has("chromium/x-window-drag") || has("application/x-moz-tabbrowser-tab") {
        return Kind::Ignore;
    }
    if let Some(m) = mimes.iter().find(|m| m.starts_with(CONTENT)) {
        let name = m[CONTENT.len()..].trim_matches('"').to_owned();
        return Kind::Content { mime: m.clone(), name };
    }
    // Before the file list: in Firefox that one only repeats the web address.
    if has(PROMISE_URL) {
        return Kind::Promise { png: has("image/png") };
    }
    if has(URI_LIST) {
        return Kind::Files;
    }
    if has(MOZ_URL) {
        return Kind::Link;
    }
    let best = ["image/png", "image/jpeg", "image/webp", "image/gif"];
    let image = best.iter().find(|m| has(m)).map(|m| m.to_string());
    if let Some(m) = image.or_else(|| mimes.iter().find(|m| m.starts_with("image/")).cloned()) {
        return Kind::Image(m);
    }
    if mimes.iter().any(|m| m.starts_with("text/") || m == "UTF8_STRING" || m == "STRING") { Kind::Text } else { Kind::Ignore }
}

impl Kind {
    /// The types to read, most important first.
    pub fn wanted(&self, mimes: &[String]) -> Vec<String> {
        let mut v = match self {
            Kind::Files => vec![URI_LIST.to_owned()],
            Kind::Content { mime, .. } | Kind::Image(mime) => vec![mime.clone()],
            Kind::Promise { png } => {
                let mut v = vec![PROMISE_URL.to_owned(), PROMISE_NAME.to_owned()];
                if *png {
                    v.push("image/png".to_owned());
                }
                return v.into_iter().filter(|w| mimes.contains(w)).collect();
            }
            Kind::Link => vec![],
            Kind::Text | Kind::Ignore => return vec![],
        };
        if mimes.iter().any(|m| m == MOZ_URL) {
            v.push(MOZ_URL.to_owned());
        }
        v
    }

    pub fn label(&self) -> String {
        match self {
            Kind::Content { name, .. } => name.clone(),
            Kind::Image(_) => "picture".into(),
            Kind::Link => "download what the link points to".into(),
            _ => "keeps its name".into(),
        }
    }

    pub fn paste_label(&self) -> &'static str {
        if *self == Kind::Files { "paste the path instead" } else { "paste the address instead" }
    }
}

/// Reads all pipes at the same time, so that a source writing them in any order cannot block.
pub fn read_all(pipes: Vec<(String, ReadPipe)>, patience: Duration) -> io::Result<Vec<Payload>> {
    let mut open: Vec<Option<ReadPipe>> = vec![];
    let mut out: Vec<Payload> = vec![];
    for (mime, p) in pipes {
        nonblocking(p.as_raw_fd())?;
        open.push(Some(p));
        out.push(Payload { mime, data: vec![] });
    }
    let mut chunk = vec![0u8; 1 << 18];
    while open.iter().any(Option::is_some) {
        let mut fds: Vec<libc::pollfd> = open
            .iter()
            .map(|p| libc::pollfd { fd: p.as_ref().map_or(-1, |p| p.as_raw_fd()), events: libc::POLLIN, revents: 0 })
            .collect();
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, patience.as_millis() as i32) };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        if n == 0 {
            // Keep what is complete; an unfinished payload would become a broken file.
            for (p, o) in open.iter().zip(&mut out) {
                if p.is_some() {
                    o.data.clear();
                }
            }
            break;
        }
        for (i, f) in fds.iter().enumerate().filter(|(_, f)| f.revents != 0) {
            let _ = f;
            match open[i].as_mut().unwrap().read(&mut chunk) {
                Ok(0) => open[i] = None,
                Ok(n) => out[i].data.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
                Err(e) => return Err(e),
            }
            if out[i].data.len() > MAX_BYTES {
                return Err(io::Error::other("too much data"));
            }
        }
    }
    Ok(out)
}

fn nonblocking(fd: RawFd) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn wait_readable(fd: &impl AsRawFd, d: Duration) -> bool {
    let mut p = libc::pollfd { fd: fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    unsafe { libc::poll(&mut p, 1, d.as_millis() as i32) > 0 }
}

/// Whether the file behind a Mozilla promise can only come from the source app itself (mail attachments).
/// Asking for the file list makes it write a temporary file, so that is done only when nothing else will do.
pub fn needs_file_list(kind: &Kind, payloads: &[Payload]) -> bool {
    let url = payloads.iter().find(|p| p.mime == PROMISE_URL).and_then(|p| wide_text(&p.data));
    let web = url.is_some_and(|u| ["http:", "https:", "data:", "blob:"].iter().any(|s| u.starts_with(s)));
    matches!(kind, Kind::Promise { .. }) && !web
}

/// The file name that comes with a Mozilla promise.
pub fn promised_name(payloads: &[Payload]) -> Option<String> {
    payloads.iter().find(|p| p.mime == PROMISE_NAME).and_then(|p| wide_text(&p.data))
}

pub fn items(kind: &Kind, payloads: Vec<Payload>) -> io::Result<Vec<Item>> {
    let mut list = vec![];
    let mut link = None;
    let mut content = None;
    let mut file_name = None;
    for p in payloads {
        match p.mime.as_str() {
            URI_LIST => list = uri_list(&p.data),
            MOZ_URL => link = moz_url(&p.data),
            PROMISE_URL => link = wide_text(&p.data).map(|u| (u, None)),
            PROMISE_NAME => file_name = wide_text(&p.data),
            _ if !p.data.is_empty() => content = Some(p),
            _ => {}
        }
    }
    let from_link = link.as_ref().and_then(|(url, _)| url_name(url));
    let found = match kind {
        Kind::Files => list,
        Kind::Content { name, .. } => content.map(|p| Item::Bytes { name: name.clone(), data: p.data }).into_iter().collect(),
        Kind::Image(_) => content
            .map(|p| Item::Bytes { name: with_extension(from_link.as_deref().unwrap_or("image"), &p.mime), data: p.data })
            .into_iter()
            .collect(),
        Kind::Promise { .. } if !list.is_empty() => list,
        Kind::Promise { .. } => {
            let picture = content.map(|p| p.data);
            match link.take() {
                Some((url, _)) => vec![Item::Url { url, name: file_name, picture }],
                None => {
                    let name = with_extension(file_name.as_deref().unwrap_or("picture"), "image/png");
                    picture.map(|data| Item::Bytes { name, data }).into_iter().collect()
                }
            }
        }
        _ => vec![],
    };
    if !found.is_empty() {
        return Ok(found);
    }
    match link {
        // Never a file on disk: Firefox lets a web page put any address here, also file:///home/you/.ssh/id_ed25519.
        Some((url, name)) => Ok(vec![Item::Url { url, name, picture: None }]),
        None => Err(io::Error::other("the other app sent no data")),
    }
}

fn uri_list(data: &[u8]) -> Vec<Item> {
    String::from_utf8_lossy(data)
        .split(['\r', '\n', '\0'])
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| file_uri(l).map_or_else(|| Item::Url { url: l.to_owned(), name: None, picture: None }, Item::Local))
        .collect()
}

/// `file:///a%20b`, `file:/a` and `file://thishost/a` -> `/a b`
pub fn file_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.get(..5).filter(|s| s.eq_ignore_ascii_case("file:")).map(|_| &uri[5..])?;
    let path = match rest.strip_prefix("//") {
        Some(r) => &r[r.find('/')?..],
        None => rest,
    };
    path.starts_with('/').then(|| PathBuf::from(OsString::from_vec(percent_decode(path))))
}

/// Mozilla's own types are always UTF-16, whatever the first character looks like.
fn wide_text(data: &[u8]) -> Option<String> {
    let units: Vec<u16> = data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let text = String::from_utf16_lossy(&units);
    let text = text.trim_start_matches('\u{feff}').trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// "address\ntitle"; Mozilla writes UTF-16, Chrome UTF-8.
fn moz_url(data: &[u8]) -> Option<(String, Option<String>)> {
    let wide = data.len() >= 2 && data.len() % 2 == 0 && (data[1] == 0 || data.starts_with(&[0xff, 0xfe]));
    let text = if wide {
        let units: Vec<u16> = data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(data).into_owned()
    };
    let text = text.trim_start_matches('\u{feff}').trim_end_matches('\0');
    let (url, title) = text.split_once('\n').unwrap_or((text, ""));
    let url = url.trim();
    (!url.is_empty()).then(|| (url.to_owned(), Some(title.trim().to_owned()).filter(|t| !t.is_empty())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(m: &[&str]) -> Kind {
        classify(&m.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }
    fn p(mime: &str, data: &[u8]) -> Payload {
        Payload { mime: mime.into(), data: data.into() }
    }

    #[test]
    fn chrome_offers() {
        let image = [MOZ_URL, "text/html", "text/plain;charset=utf-8", "text/plain", "application/octet-stream;name=\"grüße _x_.png\""];
        let k = kind(&image);
        assert_eq!(k, Kind::Content { mime: image[4].into(), name: "grüße _x_.png".into() });
        assert_eq!(k.wanted(&image.map(String::from)), [image[4], MOZ_URL]);
        assert_eq!(kind(&image[..4]), Kind::Link);
        assert_eq!(kind(&["text/html", "text/plain"]), Kind::Text);
        assert_eq!(kind(&["chromium/x-window-drag"]), Kind::Ignore);
        assert_eq!(kind(&[URI_LIST, MOZ_URL, "application/vnd.portal.filetransfer"]), Kind::Files);
        assert_eq!(kind(&[]), Kind::Ignore);
    }

    #[test]
    fn content_falls_back_to_the_address() {
        let k = Kind::Content { mime: "application/octet-stream;name=\"a.png\"".into(), name: "a.png".into() };
        let url = b"http://h/a.png\nA title";
        let got = items(&k, vec![p("application/octet-stream;name=\"a.png\"", b"PNG"), p(MOZ_URL, url)]).unwrap();
        assert_eq!(got, [Item::Bytes { name: "a.png".into(), data: b"PNG".to_vec() }]);
        let got = items(&k, vec![p("application/octet-stream;name=\"a.png\"", b""), p(MOZ_URL, url)]).unwrap();
        assert_eq!(got, [Item::Url { url: "http://h/a.png".into(), name: Some("A title".into()), picture: None }]);
        assert!(items(&k, vec![]).is_err());
        // a web page can offer this, so it is no file to copy (store::fetch refuses it)
        let got = items(&Kind::Link, vec![p(MOZ_URL, b"file:///etc/hostname\nx")]).unwrap();
        assert_eq!(got, [Item::Url { url: "file:///etc/hostname".into(), name: Some("x".into()), picture: None }]);
    }

    #[test]
    fn file_lists() {
        let got = items(&Kind::Files, vec![p(URI_LIST, b"# c\r\nfile:///a%20b/%C3%BC.txt\r\nfile://host/x\r\nhttps://h/y\r\n")]).unwrap();
        assert_eq!(got, [Item::Local("/a b/ü.txt".into()), Item::Local("/x".into()), Item::Url { url: "https://h/y".into(), name: None, picture: None }]);
        assert_eq!(file_uri("FILE:/x"), Some("/x".into()));
        assert_eq!(file_uri("file:"), None);
        assert_eq!(file_uri("fil"), None);
        assert_eq!(file_uri("üüü"), None);
    }

    #[test]
    fn mozilla_addresses_are_utf16() {
        let wide: Vec<u8> = "http://h/ü\nTitel".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(moz_url(&wide), Some(("http://h/ü".into(), Some("Titel".into()))));
        assert_eq!(moz_url(b"http://h/x"), Some(("http://h/x".into(), None)));
        assert_eq!(moz_url(b""), None);
    }

    #[test]
    fn firefox_offers() {
        let wide = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let list = [URI_LIST, MOZ_URL, PROMISE_URL, "application/x-moz-file-promise", PROMISE_NAME, "text/html", "image/png", "DELETE"];
        let k = kind(&list);
        assert_eq!(k, Kind::Promise { png: true });
        // DELETE never ends and the file list writes temporary files: neither may be asked for
        assert_eq!(k.wanted(&list.map(String::from)), [PROMISE_URL, PROMISE_NAME, "image/png"]);
        let got = items(&k, vec![p(PROMISE_URL, &wide("http://h/x")), p(PROMISE_NAME, &wide("“日本”.jpg")), p("image/png", b"P")]).unwrap();
        assert_eq!(got, [Item::Url { url: "http://h/x".into(), name: Some("“日本”.jpg".into()), picture: Some(b"P".to_vec()) }]);
        assert!(!needs_file_list(&k, &[p(PROMISE_URL, &wide("https://h/x"))]));
        // an attachment: only the mail program can deliver it
        let mail = [p(PROMISE_URL, &wide("imap://me@h/fetch?part=1.2"))];
        assert!(needs_file_list(&k, &mail));
        let got = items(&k, vec![p(PROMISE_NAME, &wide("a.pdf")), p(URI_LIST, b"file:///tmp/dnd_file/a.pdf\r\n")]).unwrap();
        assert_eq!(got, [Item::Local("/tmp/dnd_file/a.pdf".into())]);
        assert_eq!(kind(&["application/x-moz-tabbrowser-tab", "text/x-moz-text-internal", "DELETE"]), Kind::Ignore);
    }

    #[test]
    fn images_are_named_after_their_address() {
        let k = Kind::Image("image/png".into());
        let got = items(&k, vec![p("image/png", b"x"), p(MOZ_URL, b"http://h/pics/cat?w=1")]).unwrap();
        assert_eq!(got, [Item::Bytes { name: "cat.png".into(), data: b"x".to_vec() }]);
    }
}
