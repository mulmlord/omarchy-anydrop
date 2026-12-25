//! Hyprland's two sockets: requests (answered at once) and the event stream.

use crate::geom::{Rect, subtract};
use serde::Deserialize;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

/// Prefix of the custom events sent by the binds in hook.rs.
pub const EVENT: &str = "custom>>anydrop:";
/// The config was read again, which throws out all binds that are not in it.
pub const RELOADED: &str = "configreloaded>>";

fn socket(name: &str) -> io::Result<PathBuf> {
    let var = |k: &str| std::env::var(k).map_err(|_| io::Error::other(format!("{k} is not set; is this a Hyprland session?")));
    Ok(PathBuf::from(var("XDG_RUNTIME_DIR")?).join("hypr").join(var("HYPRLAND_INSTANCE_SIGNATURE")?).join(name))
}

pub fn request(cmd: &str) -> io::Result<String> {
    let mut s = UnixStream::connect(socket(".socket.sock")?)?;
    // A hung compositor must not hang the daemon for long.
    s.set_read_timeout(Some(Duration::from_millis(500)))?;
    s.set_write_timeout(Some(Duration::from_millis(500)))?;
    s.write_all(cmd.as_bytes())?;
    let mut out = Vec::new();
    s.read_to_end(&mut out)?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

pub fn events() -> io::Result<UnixStream> {
    let s = UnixStream::connect(socket(".socket2.sock")?)?;
    s.set_nonblocking(true)?;
    Ok(s)
}

pub fn cursor() -> io::Result<(i32, i32)> {
    let text = request("cursorpos")?;
    let bad = || io::Error::other(format!("unexpected cursorpos answer: {text}"));
    let (x, y) = text.trim().split_once(',').ok_or_else(bad)?;
    Ok((x.trim().parse().map_err(|_| bad())?, y.trim().parse().map_err(|_| bad())?))
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Workspace {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Client {
    pub address: String,
    pub mapped: bool,
    pub hidden: bool,
    /// False for the inactive tabs of a window group, and for windows behind a fullscreen one.
    #[serde(default = "yes")]
    pub visible: bool,
    pub at: [i32; 2],
    pub size: [i32; 2],
    pub workspace: Workspace,
    pub floating: bool,
    pub monitor: i64,
    pub class: String,
    pub title: String,
    pub pid: i32,
    pub pinned: bool,
    pub fullscreen: i32,
    pub allowed_over_fullscreen: bool,
    pub tags: Vec<String>,
}

fn yes() -> bool {
    true
}

impl Client {
    pub fn rect(&self) -> Rect {
        Rect::new(self.at[0], self.at[1], self.size[0], self.size[1])
    }

    /// The window with the title bar that Omarchy draws above floating ones; Hyprland does not count it as part of them.
    fn cover(&self) -> Rect {
        const BAR: i32 = 30;
        let r = self.rect();
        let bar = self.floating && self.fullscreen == 0 && self.tags.iter().any(|t| t.starts_with("omarchy-titlebar"));
        if bar { Rect::new(r.x, r.y - BAR, r.w, r.h + BAR) } else { r }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Monitor {
    pub id: i64,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f64,
    pub transform: i32,
    pub active_workspace: Workspace,
    pub special_workspace: Workspace,
    pub focused: bool,
}

impl Monitor {
    /// Area in the global logical layout.
    pub fn rect(&self) -> Rect {
        let s = if self.scale > 0.0 { self.scale } else { 1.0 };
        let (w, h) = if self.transform % 2 == 1 { (self.height, self.width) } else { (self.width, self.height) };
        Rect::new(self.x, self.y, (w as f64 / s).round() as i32, (h as f64 / s).round() as i32)
    }
}

pub struct Screen {
    pub clients: Vec<Client>,
    pub monitors: Vec<Monitor>,
}

/// A window together with the parts of it that nothing covers (global logical coordinates).
#[derive(Debug, Clone)]
pub struct Visible {
    pub client: Client,
    pub monitor: Monitor,
    pub parts: Vec<Rect>,
}

impl Screen {
    pub fn read() -> io::Result<Screen> {
        fn json<T: serde::de::DeserializeOwned>(cmd: &str) -> io::Result<T> {
            serde_json::from_str(&request(cmd)?).map_err(|e| io::Error::other(format!("{cmd}: {e}")))
        }
        Ok(Screen { clients: json("j/clients")?, monitors: json("j/monitors")? })
    }

    pub fn monitor_at(&self, x: i32, y: i32) -> Option<&Monitor> {
        self.monitors.iter().find(|m| m.rect().contains(x as f64, y as f64))
    }

    /// Every window that shows on some monitor, topmost first.
    pub fn stack(&self) -> Vec<(&Client, &Monitor)> {
        let mut v: Vec<(&Client, &Monitor, (bool, bool, u8, usize))> = vec![];
        for (i, c) in self.clients.iter().enumerate() {
            if !c.mapped || c.hidden || !c.visible {
                continue;
            }
            let Some(m) = self.monitors.iter().find(|m| m.id == c.monitor) else { continue };
            let special = !m.special_workspace.name.is_empty() && c.workspace.name == m.special_workspace.name;
            if !special && c.workspace.name != m.active_workspace.name && !c.pinned {
                continue;
            }
            // A fullscreen or maximized window hides the rest of its workspace, except what may float above it.
            let full = |w: &Client| w.fullscreen != 0 && w.workspace.name == c.workspace.name && w.monitor == c.monitor;
            let covered = c.fullscreen == 0 && self.clients.iter().any(full);
            if covered && !(c.floating && (c.pinned || c.allowed_over_fullscreen)) {
                continue;
            }
            let level = if c.fullscreen != 0 { 1 } else if c.floating { 2 } else { 0 };
            v.push((c, m, (c.pinned, special, level, i)));
        }
        v.sort_by(|a, b| b.2.cmp(&a.2));
        v.into_iter().map(|(c, m, _)| (c, m)).collect()
    }

    /// The visible parts of the windows `want` accepts, for each monitor they show on.
    pub fn visible(&self, want: impl Fn(&Client) -> bool) -> Vec<Visible> {
        let stack = self.stack();
        let mut out = vec![];
        for (i, (c, home)) in stack.iter().enumerate() {
            if !want(c) {
                continue;
            }
            for m in self.monitors.iter().filter(|m| m.id == home.id || c.floating) {
                let start = c.rect().intersect(&m.rect());
                let parts = stack[..i].iter().fold(vec![start], |parts, (above, home)| subtract(parts, &shown(above, home)));
                let parts: Vec<Rect> = parts.into_iter().filter(|r| !r.is_empty()).collect();
                if !parts.is_empty() {
                    out.push(Visible { client: (*c).clone(), monitor: m.clone(), parts });
                }
            }
        }
        out
    }

    pub fn window_at(&self, x: i32, y: i32) -> Option<&Client> {
        self.stack().into_iter().find(|(c, home)| shown(c, home).contains(x as f64, y as f64)).map(|(c, _)| c)
    }
}

/// Where a window is in the way of others. In the scrolling layout, columns lie outside of their monitor, at places
/// where the next one is, but only floating windows really reach over to that.
fn shown(c: &Client, home: &Monitor) -> Rect {
    if c.floating { c.cover() } else { c.cover().intersect(&home.rect()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(name: &str, ws: &str, r: Rect, floating: bool) -> Client {
        Client {
            address: name.into(),
            mapped: true,
            visible: true,
            at: [r.x, r.y],
            size: [r.w, r.h],
            workspace: Workspace { name: ws.into() },
            floating,
            ..Default::default()
        }
    }
    fn mon(ws: &str, special: &str) -> Monitor {
        Monitor {
            width: 2560,
            height: 1600,
            scale: 1.6,
            active_workspace: Workspace { name: ws.into() },
            special_workspace: Workspace { name: special.into() },
            ..Default::default()
        }
    }
    fn parts(s: &Screen, a: &str) -> Vec<Rect> {
        s.visible(|c| c.address == a).pop().map(|v| v.parts).unwrap_or_default()
    }

    #[test]
    fn logical_monitor_size() {
        assert_eq!(mon("1", "").rect(), Rect::new(0, 0, 1600, 1000));
        assert_eq!(Monitor { transform: 1, ..mon("1", "") }.rect(), Rect::new(0, 0, 1000, 1600));
    }

    #[test]
    fn floating_windows_cover_tiled_ones() {
        let t = Rect::new(0, 0, 800, 1000);
        let f = Rect::new(400, 0, 800, 1000);
        // listed first, still above: tiled windows are always below floating ones
        let s = Screen { clients: vec![win("f", "1", f, true), win("t", "1", t, false)], monitors: vec![mon("1", "")] };
        assert_eq!(parts(&s, "t"), [Rect::new(0, 0, 400, 1000)]);
        assert_eq!(parts(&s, "f"), [f]);
        assert_eq!(s.window_at(500, 5).unwrap().address, "f");
    }

    #[test]
    fn hidden_and_other_workspaces_do_not_count() {
        let r = Rect::new(0, 0, 100, 100);
        let mut h = win("h", "1", r, false);
        h.hidden = true;
        let mut tab = win("t", "1", r, false);
        tab.visible = false;
        let s = Screen { clients: vec![h, tab, win("o", "2", r, false), win("s", "special:x", r, true)], monitors: vec![mon("1", "")] };
        assert!(s.stack().is_empty());
        let open = Screen { monitors: vec![mon("1", "special:x")], clients: vec![win("s", "special:x", r, false), win("n", "1", r, true)] };
        assert_eq!(parts(&open, "s"), [r]);
        assert!(parts(&open, "n").is_empty());
    }

    #[test]
    fn fullscreen_hides_its_workspace() {
        let mut full = win("full", "1", Rect::new(0, 0, 1600, 1000), false);
        full.fullscreen = 2;
        let s = Screen { clients: vec![full, win("t", "1", Rect::new(0, 0, 10, 10), true)], monitors: vec![mon("1", "")] };
        assert!(parts(&s, "t").is_empty());
        assert_eq!(parts(&s, "full").len(), 1);
    }

    #[test]
    fn reads_real_json() {
        let c: Client = serde_json::from_str(
            r#"{"address":"0x1","mapped":true,"hidden":false,"at":[2400,270],"size":[1600,900],"workspace":{"address":"special:noca","type":"special","name":"special:noca"},
               "floating":true,"monitor":0,"class":"foot","title":"~","pid":25,"pinned":false,"fullscreen":0,"allowedOverFullscreen":true,"tags":[]}"#,
        ).unwrap();
        assert!(c.allowed_over_fullscreen && c.workspace.name == "special:noca" && c.pid == 25);
    }

    #[test]
    fn title_bars_cover_what_is_behind() {
        let mut files = win("f", "1", Rect::new(100, 200, 300, 200), true);
        files.tags = vec!["omarchy-titlebar*".into()];
        let monitors = vec![Monitor { width: 1000, height: 1000, scale: 1.0, active_workspace: Workspace { name: "1".into() }, ..Default::default() }];
        let mut s = Screen { clients: vec![win("t", "1", Rect::new(0, 0, 1000, 1000), false), files], monitors };
        assert_eq!(s.window_at(150, 180).unwrap().address, "f");
        assert!(!s.visible(|c| c.address == "t")[0].parts.iter().any(|p| p.contains(150.0, 180.0)));
        s.clients[1].floating = false;
        assert_eq!(s.window_at(150, 180).unwrap().address, "t");
    }

    #[test]
    fn scrolled_out_columns_are_not_on_the_next_monitor() {
        let m = |id: i64, x: i32, ws: &str| Monitor { id, x, width: 1000, height: 500, scale: 1.0, active_workspace: Workspace { name: ws.into() }, ..Default::default() };
        let on = |mut c: Client, id: i64| {
            c.monitor = id;
            c
        };
        let next = on(win("next", "2", Rect::new(1000, 0, 1000, 500), false), 1);
        let column = on(win("column", "1", Rect::new(900, 0, 600, 500), false), 0);
        let s = Screen { clients: vec![next, column], monitors: vec![m(0, 0, "1"), m(1, 1000, "2")] };
        assert_eq!(parts(&s, "next"), [Rect::new(1000, 0, 1000, 500)]);
        assert_eq!(parts(&s, "column"), [Rect::new(900, 0, 100, 500)]);
        assert_eq!((s.window_at(1100, 5).unwrap().address.as_str(), s.window_at(950, 5).unwrap().address.as_str()), ("next", "column"));
        // a floating window does reach over, and is a target on both
        let mut s = s;
        s.clients[1].floating = true;
        assert_eq!(s.window_at(1100, 5).unwrap().address, "column");
        assert_eq!(s.visible(|c| c.address == "column").len(), 2);
        assert_eq!(parts(&s, "next"), [Rect::new(1500, 0, 500, 500)]);
    }

    #[test]
    fn pinned_windows_are_above_the_scratchpad() {
        let r = Rect::new(0, 0, 100, 100);
        let mut pinned = win("p", "1", r, true);
        pinned.pinned = true;
        let s = Screen { monitors: vec![mon("2", "special:x")], clients: vec![pinned, win("s", "special:x", Rect::new(50, 0, 100, 100), true)] };
        assert_eq!(s.window_at(60, 5).unwrap().address, "p");
        assert_eq!(parts(&s, "s"), [Rect::new(100, 0, 50, 100)]);
    }
}
