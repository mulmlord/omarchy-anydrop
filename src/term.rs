//! Which folder is "the folder of this terminal"? Follows the terminal to its shell, to the program in the foreground,
//! and through tmux and herdr to the single pane under the pointer. Measurements: docs/research/panes.md.

use crate::geom::Rect;
use crate::hypr::Screen;
use serde_json::Value;
use std::fs;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// A part of a terminal window with a folder of its own, in window coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct Pane {
    pub rect: Rect,
    pub dir: Option<PathBuf>,
    /// Something the user should know before dropping here.
    pub note: Option<String>,
}

/// Process names, as in /proc/PID/comm (cut to 15 characters by the kernel).
const TERMINALS: &[&str] = &[
    "foot", "footclient", "alacritty", "kitty", "ghostty", "wezterm-gui", "konsole", "gnome-terminal-", "ptyxis", "kgx", "xterm", "st",
    "urxvt", "rio", "xfce4-terminal", "tilix", "contour", "warp-terminal",
];
const REMOTE: &[&str] = &["ssh", "mosh-client", "telnet", "et", "autossh", "docker", "podman", "machinectl", "nerdctl"];

pub fn is_terminal(pid: i32) -> bool {
    pid > 0 && comm(pid).is_some_and(|c| TERMINALS.contains(&c.as_str()))
}

fn comm(pid: i32) -> Option<String> {
    Some(fs::read_to_string(format!("/proc/{pid}/comm")).ok()?.trim_end().to_owned())
}

struct Stat {
    group: i32,
    session: i32,
    tty: i32,
    foreground: i32,
}

fn stat(pid: i32) -> Option<Stat> {
    parse_stat(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

fn parse_stat(line: &str) -> Option<Stat> {
    // The name in parentheses may itself contain spaces and parentheses.
    let f: Vec<&str> = line[line.rfind(')')? + 1..].split_whitespace().collect();
    let n = |i: usize| f.get(i)?.parse().ok();
    Some(Stat { group: n(2)?, session: n(3)?, tty: n(4)?, foreground: n(5)? })
}

fn children(pid: i32) -> Vec<i32> {
    let Ok(tasks) = fs::read_dir(format!("/proc/{pid}/task")) else { return vec![] };
    tasks
        .flatten()
        .filter_map(|t| fs::read_to_string(t.path().join("children")).ok())
        .flat_map(|s| s.split_whitespace().filter_map(|w| w.parse().ok()).collect::<Vec<i32>>())
        .collect()
}

/// Size of a pty in cells and pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Grid {
    cols: i32,
    rows: i32,
    xpx: i32,
    ypx: i32,
}

fn grid(shell: i32) -> Option<Grid> {
    let tty = fs::read_link(format!("/proc/{shell}/fd/0")).ok().filter(|p| p.starts_with("/dev/pts"))?;
    let f = fs::OpenOptions::new().read(true).custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK).open(tty).ok()?;
    let mut w: libc::winsize = unsafe { std::mem::zeroed() };
    if unsafe { libc::ioctl(f.as_raw_fd(), libc::TIOCGWINSZ, &mut w) } != 0 || w.ws_col == 0 || w.ws_row == 0 {
        return None;
    }
    Some(Grid { cols: w.ws_col.into(), rows: w.ws_row.into(), xpx: w.ws_xpixel.into(), ypx: w.ws_ypixel.into() })
}

/// Maps cells to window coordinates.
#[derive(Debug, Clone, Copy)]
struct Cells {
    grid: Grid,
    size: (i32, i32),
    scale: f64,
    pad: (f64, f64),
}

impl Cells {
    fn new(grid: Grid, size: (i32, i32), scale: f64, pad: Option<(i32, i32)>) -> Cells {
        let (w, h) = (size.0 as f64 * scale, size.1 as f64 * scale);
        let mut grid = grid;
        if grid.xpx == 0 || grid.ypx == 0 {
            (grid.xpx, grid.ypx) = (w as i32, h as i32);
        }
        let spare = ((w - grid.xpx as f64).max(0.0), (h - grid.ypx as f64).max(0.0));
        let pad = match pad {
            // foot keeps the grid at the top left and leaves the rest of the window empty.
            Some((x, y)) => ((x as f64 * scale).floor().min(spare.0), (y as f64 * scale).floor().min(spare.1)),
            None => (spare.0 / 2.0, spare.1 / 2.0),
        };
        Cells { grid, size, scale, pad }
    }

    fn x(&self, col: i32) -> i32 {
        ((self.pad.0 + col as f64 * self.grid.xpx as f64 / self.grid.cols as f64) / self.scale).round() as i32
    }
    fn y(&self, row: i32) -> i32 {
        ((self.pad.1 + row as f64 * self.grid.ypx as f64 / self.grid.rows as f64) / self.scale).round() as i32
    }

    /// Cells at the border of the grid also get the empty space up to the window's edge.
    fn rect(&self, col: i32, row: i32, w: i32, h: i32) -> Rect {
        let x0 = if col <= 0 { 0 } else { self.x(col) };
        let y0 = if row <= 0 { 0 } else { self.y(row) };
        let x1 = if col + w >= self.grid.cols { self.size.0 } else { self.x(col + w) };
        let y1 = if row + h >= self.grid.rows { self.size.1 } else { self.y(row + h) };
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }
}

/// `pad` from foot.ini. `None` if the grid is centred.
fn foot_pad(conf: &str) -> Option<(i32, i32)> {
    let v = conf.lines().map(|l| l.split('#').next().unwrap_or("").trim()).filter_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == "pad").then(|| v.trim())
    }).next_back().unwrap_or("0x0");
    let mut words = v.split_whitespace();
    let (x, y) = words.next()?.split_once('x')?;
    if words.next() == Some("center") {
        return None;
    }
    Some((x.parse().ok()?, y.split('x').next()?.parse().ok()?))
}

/// All panes of the terminal window belonging to process `pid`.
pub fn panes(pid: i32, size: (i32, i32), scale: f64) -> Vec<Pane> {
    let whole = |dir: Option<PathBuf>, note: Option<String>| vec![Pane { rect: Rect::new(0, 0, size.0, size.1), dir, note }];
    let pad = match comm(pid).as_deref() {
        Some("foot" | "footclient") => {
            let home = std::env::var("HOME").unwrap_or_default();
            let conf = std::env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| format!("{home}/.config"));
            foot_pad(&fs::read_to_string(format!("{conf}/foot/foot.ini")).unwrap_or_default())
        }
        _ => None,
    };
    // A terminal runs its shell as the leader of a new session on a new pty.
    let mut shells: Vec<i32> = children(pid).into_iter().filter(|&c| stat(c).is_some_and(|s| s.session == c && s.tty != 0)).collect();
    if shells.len() > 1 {
        // One process with several windows or tabs: only the size can tell which shell belongs to this window.
        let fits = |g: Grid| {
            let gap = (size.0 as f64 * scale - g.xpx as f64, size.1 as f64 * scale - g.ypx as f64);
            let cell = (g.xpx as f64 / g.cols as f64, g.ypx as f64 / g.rows as f64);
            let pad = pad.unwrap_or((0, 0));
            gap.0 >= 0.0 && gap.1 >= 0.0 && gap.0 < 2.0 * pad.0 as f64 * scale + cell.0 + 1.0 && gap.1 < 2.0 * pad.1 as f64 * scale + cell.1 + 1.0
        };
        shells.retain(|&s| grid(s).is_some_and(fits));
    }
    let [shell] = shells[..] else {
        return whole(None, Some("cannot tell which folder this window is in".into()));
    };
    // Not only the leader: `bash -c "tmux attach || tmux new"` keeps bash as the leader of tmux's group.
    let client = foreground(shell).into_iter().find_map(|p| multiplexer(p).map(|tmux| (p, tmux)));
    if let Some((client, is_tmux)) = client {
        let found = grid(shell).map(|g| Cells::new(g, size, scale, pad)).and_then(|c| if is_tmux { tmux(client, &c) } else { herdr(client, &c) });
        // The folder in which the client was started says nothing about its panes, so no guess here.
        return found.filter(|p| !p.is_empty()).unwrap_or_else(|| whole(None, Some("cannot tell which folder this pane is in".into())));
    }
    let (dir, note) = folder(shell);
    whole(dir, note)
}

/// The programs that currently own the terminal of `shell`, the leader of their process group first.
fn foreground(shell: i32) -> Vec<i32> {
    const MOST: usize = 400; // a big build may have thousands
    let Some(group) = stat(shell).map(|s| s.foreground).filter(|&f| f > 0 && comm(f).is_some()) else { return vec![shell] };
    let (mut out, mut open, mut seen) = (vec![group], vec![shell], 0);
    while let Some(p) = open.pop().filter(|_| seen < MOST) {
        seen += 1;
        if p != group && stat(p).is_some_and(|s| s.group == group) {
            out.push(p);
        }
        open.extend(children(p));
    }
    out
}

/// Whether the user is typing into this program. Helpers of other programs have a pipe there instead.
fn on_tty(pid: i32) -> bool {
    fs::read_link(format!("/proc/{pid}/fd/0")).map_or(true, |p| p.starts_with("/dev/pts") || p.starts_with("/dev/tty"))
}

/// `Some(true)` for a tmux client, `Some(false)` for herdr.
fn multiplexer(pid: i32) -> Option<bool> {
    let tmux = match comm(pid)?.as_str() {
        "tmux: client" => true,
        "herdr" => false,
        _ => return None,
    };
    on_tty(pid).then_some(tmux)
}

/// Whether this program shows a shell on another machine or in a container.
fn is_remote(pid: i32) -> bool {
    let Some(name) = comm(pid).filter(|c| REMOTE.contains(&c.as_str())) else { return false };
    let container = ["docker", "podman", "machinectl", "nerdctl"].contains(&name.as_str());
    on_tty(pid) && (!container || args(pid).iter().any(|a| ["run", "exec", "attach", "start", "shell", "login"].contains(&a.as_str())))
}

/// What is known about a set of foreground programs: a warning, and whether their folder is worth anything.
fn judge(programs: &[i32]) -> Option<(&'static str, bool)> {
    if programs.iter().any(|&p| is_remote(p)) {
        return Some((REMOTE_NOTE, true));
    }
    programs.iter().any(|&p| multiplexer(p).is_some()).then_some((NESTED_NOTE, false))
}

/// Folder of the program that currently owns the terminal of `shell`.
fn folder(shell: i32) -> (Option<PathBuf>, Option<String>) {
    let programs = foreground(shell);
    let own = cwd(shell);
    if let Some((note, usable)) = judge(&programs) {
        return (own.filter(|_| usable), Some(note.into()));
    }
    // yazi, nvim and nested shells change their own folder, so theirs counts. A program that went to a place
    // where nothing can be saved, or that belongs to root, does not say anything about where the user is.
    let dir = cwd(programs[0]).filter(|d| writable(d)).or(own);
    let note = match &dir {
        Some(d) if !writable(d) => Some(READ_ONLY_NOTE.into()),
        Some(_) => None,
        None => {
            let gone = fs::read_link(format!("/proc/{shell}/cwd")).is_ok_and(|p| p.to_string_lossy().ends_with(" (deleted)"));
            Some(if gone { "this folder no longer exists" } else { UNKNOWN_NOTE }.into())
        }
    };
    (dir, note)
}

const READ_ONLY_NOTE: &str = "this folder is read-only";
const UNKNOWN_NOTE: &str = "cannot tell which folder this is";
const NESTED_NOTE: &str = "tmux or herdr inside this pane: folder unknown";
const REMOTE_NOTE: &str = "remote session: saves on this laptop, not in there";

fn cwd(pid: i32) -> Option<PathBuf> {
    // A deleted folder reads as "/path (deleted)" and fails this check.
    fs::read_link(format!("/proc/{pid}/cwd")).ok().filter(|p| p.is_dir())
}

fn writable(p: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(p.as_os_str().as_bytes()).is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0)
}

fn args(pid: i32) -> Vec<String> {
    let raw = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    raw.split(|&b| b == 0).map(|w| String::from_utf8_lossy(w).into_owned()).collect()
}

/// Value of `-S x`, `-Sx`, `--session x` or `--session=x`.
fn option(args: &[String], name: &str) -> Option<String> {
    args.iter().enumerate().skip(1).find_map(|(i, a)| {
        let rest = a.strip_prefix(name)?;
        if rest.is_empty() { args.get(i + 1).cloned() } else { Some(rest.trim_start_matches('=').to_owned()) }
    })
}

// ---- tmux -----------------------------------------------------------------------------------------------------------

const TMUX_PANES: &str = "#{pane_left}\t#{pane_top}\t#{pane_width}\t#{pane_height}\t#{pane_active}\t#{window_zoomed_flag}\t#{status}\t#{status-position}\t#{pane_pid}\t#{pane_path}";

fn run_tmux(sock: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("tmux").arg("-S").arg(sock).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn tmux(client: i32, cells: &Cells) -> Option<Vec<Pane>> {
    let mut socks: Vec<PathBuf> = option(&args(client), "-S").map(PathBuf::from).into_iter().collect();
    let base = std::env::var("TMUX_TMPDIR").unwrap_or_else(|_| "/tmp".into());
    let uid = unsafe { libc::getuid() };
    let dir = format!("{base}/tmux-{uid}");
    // In /tmp somebody else could have made it, and a tmux server can give orders to its clients.
    if fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o022 == 0) {
        socks.extend(fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()));
    }
    // The client's socket has no name of its own, so each server is asked whether it knows this client.
    for sock in socks {
        let Some(list) = run_tmux(&sock, &["list-clients", "-F", "#{client_pid}\t#{session_id}\t#{window_offset_x}\t#{window_offset_y}"]) else { continue };
        let Some(line) = list.lines().map(|l| l.split('\t').collect::<Vec<_>>()).find(|f| f[0] == client.to_string()) else { continue };
        let session = line.get(1)?;
        // Empty unless the window is larger than this client, which then shows only a part of it.
        let offset = |i: usize| line.get(i).and_then(|v| v.parse().ok()).unwrap_or(0);
        let text = run_tmux(&sock, &["list-panes", "-t", &format!("{session}:"), "-F", TMUX_PANES])?;
        return Some(tmux_panes(&text, cells, (offset(2), offset(3)), |shell, path| {
            let (dir, note) = folder(shell);
            // tmux keeps the last reported address, even after the ssh that sent it has ended.
            let busy = stat(shell).is_some_and(|s| s.foreground != shell);
            (dir, note.or_else(|| (busy && elsewhere(path)).then(|| REMOTE_NOTE.into())))
        }));
    }
    None
}

fn tmux_panes(text: &str, cells: &Cells, offset: (i32, i32), folder: impl Fn(i32, &str) -> (Option<PathBuf>, Option<String>)) -> Vec<Pane> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.splitn(10, '\t').collect();
            let n = |i: usize| f.get(i)?.parse::<i32>().ok();
            let zoomed = n(5)? == 1;
            if zoomed && n(4)? != 1 {
                return None; // hidden behind the zoomed pane, but still listed with its old place
            }
            let status = match f[6] {
                "off" => 0,
                "on" => 1,
                s => s.parse().unwrap_or(1),
            };
            let above = if f[7] == "top" { status } else { 0 };
            let rect = if zoomed {
                cells.rect(0, above, cells.grid.cols, cells.grid.rows - status)
            } else {
                let (left, top) = (n(0)? - offset.0, n(1)? - offset.1);
                let (x0, x1) = (left.max(0), (left + n(2)?).min(cells.grid.cols));
                let (y0, y1) = (top.max(0), (top + n(3)?).min(cells.grid.rows - status));
                if x1 <= x0 || y1 <= y0 {
                    return None; // outside the part that this client shows
                }
                cells.rect(x0, y0 + above, x1 - x0, y1 - y0)
            };
            let (dir, note) = folder(n(8)?, f.get(9).unwrap_or(&""));
            Some(Pane { rect, dir, note })
        })
        .collect()
}

/// Whether a `file://host/path` reported by the shell names another machine.
fn elsewhere(uri: &str) -> bool {
    let Some(host) = uri.strip_prefix("file://").and_then(|r| r.split('/').next()) else { return false };
    let own = fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    !host.is_empty() && host != "localhost" && !host.eq_ignore_ascii_case(own.trim())
}

// ---- herdr ----------------------------------------------------------------------------------------------------------

fn herdr(client: i32, cells: &Cells) -> Option<Vec<Pane>> {
    let args = args(client);
    if option(&args, "--remote").is_some() || option(&args, "--machine").is_some() {
        return Some(vec![Pane { rect: Rect::new(0, 0, cells.size.0, cells.size.1), dir: cwd(client), note: Some(REMOTE_NOTE.into()) }]);
    }
    let home = std::env::var("HOME").ok()?;
    let conf = std::env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| format!("{home}/.config"));
    let base = PathBuf::from(conf).join("herdr");
    let sock = match herdr_session(&args) {
        Some(s) => base.join("sessions").join(s).join("herdr.sock"),
        None => base.join("herdr.sock"),
    };
    let snap = herdr_call(&sock, "session.snapshot", "{}").ok()?;
    let programs = |pane: &str| {
        let info = herdr_call(&sock, "pane.process_info", &serde_json::json!({ "pane_id": pane }).to_string()).unwrap_or_default();
        let list = info["result"]["process_info"]["foreground_processes"].as_array().or(info["result"]["foreground_processes"].as_array());
        let pids: Vec<i32> = list.into_iter().flatten().filter_map(|p| p["pid"].as_i64()).map(|p| p as i32).collect();
        judge(&pids)
    };
    let mut panes = herdr_panes(&snap["result"]["snapshot"], cells, programs)?;
    // Each window may show another tab, but the server only tells about the one used last.
    let same = |p: i32| p != client && multiplexer(p) == Some(false) && stat(p).is_some_and(|s| s.tty != 0) && herdr_session(&self::args(p)) == herdr_session(&args);
    if processes().any(same) {
        for p in &mut panes {
            p.note.get_or_insert_with(|| "several herdr windows: this may be the folder of another tab".into());
        }
    }
    Some(panes)
}

/// `herdr --session NAME` or `herdr session attach NAME`
fn herdr_session(args: &[String]) -> Option<String> {
    option(args, "--session").or_else(|| args.windows(3).find(|w| w[0] == "session" && w[1] == "attach").map(|w| w[2].clone()))
}

fn processes() -> impl Iterator<Item = i32> {
    fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse().ok())
}

fn herdr_call(sock: &Path, method: &str, params: &str) -> io::Result<Value> {
    let mut s = UnixStream::connect(sock)?;
    s.set_read_timeout(Some(Duration::from_millis(400)))?;
    s.set_write_timeout(Some(Duration::from_millis(400)))?;
    s.write_all(format!("{{\"id\":\"1\",\"method\":\"{method}\",\"params\":{params}}}\n").as_bytes())?;
    // The answer is one line; the server may keep the connection open.
    let (mut data, mut chunk) = (Vec::new(), [0u8; 1 << 16]);
    while !data.ends_with(b"\n") {
        match s.read(&mut chunk)? {
            0 => break,
            n => data.extend_from_slice(&chunk[..n]),
        }
    }
    serde_json::from_slice(&data).map_err(io::Error::other)
}

fn herdr_panes(snap: &Value, cells: &Cells, judge: impl Fn(&str) -> Option<(&'static str, bool)>) -> Option<Vec<Pane>> {
    let tab = snap["focused_tab_id"].as_str()?;
    let layout = snap["layouts"].as_array()?.iter().find(|l| l["tab_id"].as_str() == Some(tab))?;
    let num = |v: &Value, k: &str| v[k].as_i64().map(|n| n as i32);
    let area = &layout["area"];
    // The sidebar is left of the pane area and the tab bar above it; the area itself starts at 0,0.
    let (left, top) = (cells.grid.cols - num(area, "width")?, cells.grid.rows - num(area, "height")?);
    if !(0..=80).contains(&left) || !(0..=4).contains(&top) {
        return None; // the layout belongs to another, differently sized client
    }
    let list = snap["panes"].as_array()?;
    let info = |id: &str| {
        let p = list.iter().find(|p| p["pane_id"].as_str() == Some(id));
        let dirs: Vec<PathBuf> = p.into_iter().flat_map(|p| [&p["foreground_cwd"], &p["cwd"]]).filter_map(|v| v.as_str()).map(PathBuf::from).filter(|d| d.is_dir()).collect();
        let dir = dirs.iter().find(|d| writable(d)).or(dirs.first()).cloned();
        match (judge(id), &dir) {
            (Some((note, usable)), _) => (dir.filter(|_| usable), Some(note.to_owned())),
            (None, Some(d)) if !writable(d) => (dir, Some(READ_ONLY_NOTE.into())),
            (None, None) => (None, Some(UNKNOWN_NOTE.into())),
            (None, Some(_)) => (dir, None),
        }
    };
    if layout["zoomed"].as_bool() == Some(true) {
        let (dir, note) = info(layout["focused_pane_id"].as_str()?);
        let rect = cells.rect(left, top, cells.grid.cols - left, cells.grid.rows - top);
        return Some(vec![Pane { rect, dir, note }]);
    }
    layout["panes"].as_array()?.iter().map(|p| {
        let r = &p["rect"];
        let rect = cells.rect(left + num(r, "x")?, top + num(r, "y")?, num(r, "width")?, num(r, "height")?);
        let (dir, note) = info(p["pane_id"].as_str()?);
        Some(Pane { rect, dir, note })
    }).collect()
}

/// The pane at or closest to a point.
pub fn nearest(panes: &[Pane], x: f64, y: f64) -> Option<usize> {
    let gap = |r: &Rect| {
        let dx = (r.x as f64 - x).max(x - r.right() as f64).max(0.0);
        let dy = (r.y as f64 - y).max(y - r.bottom() as f64).max(0.0);
        dx * dx + dy * dy
    };
    (0..panes.len()).min_by(|&a, &b| gap(&panes[a].rect).total_cmp(&gap(&panes[b].rect)))
}

/// Folder of the terminal at a place on the screen.
pub fn dir_at(at: (i32, i32)) -> Option<PathBuf> {
    let screen = Screen::read().ok()?;
    let w = screen.window_at(at.0, at.1).filter(|w| is_terminal(w.pid))?;
    let scale = screen.monitors.iter().find(|m| m.id == w.monitor)?.scale;
    let panes = panes(w.pid, (w.size[0], w.size[1]), scale);
    let i = nearest(&panes, (at.0 - w.at[0]) as f64, (at.1 - w.at[1]) as f64)?;
    panes[i].dir.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    const G: Grid = Grid { cols: 100, rows: 40, xpx: 700, ypx: 680 };

    #[test]
    fn stat_lines_with_odd_names() {
        let s = parse_stat("12 (a) (b c)) S 1 12 13 34816 99 4194304 0").unwrap();
        assert_eq!((s.group, s.session, s.tty, s.foreground), (12, 13, 34816, 99));
        assert!(stat(std::process::id() as i32).is_some());
    }

    #[test]
    fn measured_foot_geometry() {
        // docs/research/panes.md: 503x477 at scale 1 -> 67x26 cells of 7x17; at 1.6 -> 63x27 cells of 12x26, origin 22 px
        let c = Cells::new(Grid { cols: 67, rows: 26, xpx: 469, ypx: 442 }, (503, 477), 1.0, Some((14, 14)));
        assert_eq!((c.x(0), c.x(10), c.y(0), c.y(2)), (14, 84, 14, 48));
        let c = Cells::new(Grid { cols: 63, rows: 27, xpx: 756, ypx: 702 }, (503, 477), 1.6, Some((14, 14)));
        assert_eq!((c.x(0), c.x(8)), (14, 74));
        assert_eq!(c.rect(0, 0, 63, 27), Rect::new(0, 0, 503, 477));
    }

    #[test]
    fn foot_padding() {
        assert_eq!(foot_pad("[main]\nfont=x\npad=14x14\n"), Some((14, 14)));
        assert_eq!(foot_pad("pad = 5x6 center # c"), None);
        assert_eq!(foot_pad("#pad=9x9\n"), Some((0, 0)));
        assert_eq!(foot_pad("pad=5x6 center-when-fullscreen"), Some((5, 6)));
    }

    #[test]
    fn tmux_layouts() {
        let c = Cells::new(G, (700, 680), 1.0, Some((0, 0)));
        let f = |p: i32, path: &str| (Some(PathBuf::from(format!("/{p}"))), elsewhere(path).then(|| REMOTE_NOTE.into()));
        let two = "0\t0\t50\t39\t0\t0\ton\ttop\t11\t\n51\t0\t49\t39\t1\t0\ton\ttop\t12\tfile://otherbox/srv\n";
        let p = tmux_panes(two, &c, (0, 0), f);
        assert_eq!(p[0], Pane { rect: Rect::new(0, 17, 350, 663), dir: Some("/11".into()), note: None });
        assert_eq!((p[1].rect, p[1].note.is_some()), (Rect::new(357, 17, 343, 663), true));
        let zoomed = two.replace("\t0\ton", "\t1\ton");
        let p = tmux_panes(&zoomed, &c, (0, 0), f);
        assert_eq!((p.len(), p[0].rect, p[0].dir.clone()), (1, Rect::new(0, 17, 700, 663), Some("/12".into())));
        // a second, larger window on the same session: this one shows columns 100..200 and rows 0..39 of 200x79
        let big = "0\t0\t100\t79\t0\t0\ton\tbottom\t11\t\n101\t0\t99\t79\t1\t0\ton\tbottom\t12\t\n";
        let p = tmux_panes(big, &c, (100, 0), f);
        assert_eq!((p.len(), p[0].rect, p[0].dir.clone()), (1, Rect::new(7, 0, 693, 663), Some("/12".into())));
    }

    #[test]
    fn herdr_layouts() {
        let c = Cells::new(G, (700, 680), 1.0, Some((0, 0)));
        let snap: Value = serde_json::from_str(r#"{"focused_tab_id":"t2","panes":[{"pane_id":"a","cwd":"/","foreground_cwd":"/tmp"},{"pane_id":"b","cwd":"/tmp"}],
            "layouts":[{"tab_id":"t1"},{"tab_id":"t2","area":{"x":0,"y":0,"width":68,"height":39},"zoomed":false,"focused_pane_id":"b",
              "panes":[{"pane_id":"a","rect":{"x":0,"y":0,"width":34,"height":39}},{"pane_id":"b","rect":{"x":34,"y":0,"width":34,"height":39}}]}]}"#).unwrap();
        let p = herdr_panes(&snap, &c, |p| (p == "b").then_some((REMOTE_NOTE, true))).unwrap();
        assert_eq!((p[0].note.is_some(), p[1].note.is_some()), (false, true));
        assert_eq!((p[0].rect, p[1].rect), (Rect::new(224, 17, 238, 663), Rect::new(462, 17, 238, 663)));
        assert_eq!(p[0].dir, Some("/tmp".into()));
        assert_eq!(nearest(&p, 3.0, 3.0), Some(0));
        assert_eq!(nearest(&p, 690.0, 3.0), Some(1));
        let mut z = snap.clone();
        z["layouts"][1]["zoomed"] = true.into();
        assert_eq!(herdr_panes(&z, &c, |_| None).unwrap()[0].rect, Rect::new(224, 17, 476, 663));
        assert_eq!(herdr_panes(&z, &c, |_| Some((NESTED_NOTE, false))).unwrap()[0].dir, None);
        let mut other = snap;
        other["layouts"][1]["area"]["width"] = 300.into();
        assert!(herdr_panes(&other, &c, |_| None).is_none());
    }

    #[test]
    fn options() {
        let a: Vec<String> = ["tmux", "-S", "/x", "--session=ab", "-Ly"].map(String::from).to_vec();
        assert_eq!(option(&a, "-S").as_deref(), Some("/x"));
        assert_eq!(option(&a, "--session").as_deref(), Some("ab"));
        assert_eq!(option(&a, "--remote"), None);
        assert_eq!(herdr_session(&["herdr", "session", "attach", "foo"].map(String::from)).as_deref(), Some("foo"));
        assert!(elsewhere("file://nowhere.invalid/x") && !elsewhere("file:///x") && !elsewhere("/x"));
    }

    #[test]
    fn follows_a_real_pty_to_the_foreground_program() {
        // `script` plays the terminal: its child is a session leader on a new pty.
        let mut term = Command::new("script").args(["-qfc", "cd /tmp && sleep 5", "/dev/null"])
            .stdin(Stdio::null()).stdout(Stdio::null()).spawn().unwrap();
        let pid = term.id() as i32;
        let mut got = None;
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(20));
            got = panes(pid, (800, 600), 1.0)[0].dir.clone();
            if got.as_deref() == Some(Path::new("/tmp")) {
                break;
            }
        }
        let _ = term.kill();
        let _ = term.wait();
        assert_eq!(got.as_deref(), Some(Path::new("/tmp")));
    }

    /// Runs a script on a new pty, like a terminal does, until `check` is content.
    fn on_a_pty(script: &str, check: impl Fn(i32) -> bool) -> bool {
        let mut term = Command::new("script").args(["-qfc", script, "/dev/null"])
            .stdin(Stdio::null()).stdout(Stdio::null()).spawn().unwrap();
        let ok = (0..60).any(|_| {
            std::thread::sleep(Duration::from_millis(20));
            check(term.id() as i32)
        });
        let _ = term.kill();
        let _ = term.wait();
        ok
    }

    #[test]
    fn finds_programs_below_the_leader() {
        // a program called ssh, as a child of bash in bash's process group (launchers, reconnect loops)
        let dir = std::env::temp_dir().join(format!("anydrop-term-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::copy("/usr/bin/sleep", dir.join("ssh")).unwrap();
        let note = |pid: i32| panes(pid, (800, 600), 1.0)[0].note.clone();
        let typed = format!("bash -c '{}/ssh 5; true'", dir.display());
        assert!(on_a_pty(&typed, |p| note(p).as_deref() == Some(REMOTE_NOTE)));
        // the same program as a helper with a pipe (git push, an editor's language server) is no remote session
        let helper = format!("bash -c 'echo | {}/ssh 5; true'", dir.display());
        assert!(!on_a_pty(&helper, |p| note(p).as_deref() == Some(REMOTE_NOTE)));
        let _ = fs::remove_dir_all(dir);
    }
}
