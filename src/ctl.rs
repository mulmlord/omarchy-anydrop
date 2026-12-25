//! The daemon's control socket and its systemd notifications.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::net::{UnixDatagram, UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

pub enum Command {
    Ping,
    /// Show the files of the folder under the pointer.
    Pick,
    Drag(Vec<PathBuf>),
}

fn path() -> io::Result<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| io::Error::other("XDG_RUNTIME_DIR is not set"))?;
    Ok(PathBuf::from(dir).join("anydrop.sock"))
}

pub fn listen() -> io::Result<UnixListener> {
    let p = path()?;
    if UnixStream::connect(&p).is_ok() {
        return Err(io::Error::other("anydrop is already running"));
    }
    let _ = std::fs::remove_file(&p);
    let l = UnixListener::bind(p)?;
    l.set_nonblocking(true)?;
    Ok(l)
}

/// Client side: sends NUL-separated words and returns the answer.
pub fn send(cmd: &Command) -> io::Result<()> {
    let mut data = Vec::new();
    match cmd {
        Command::Ping => data.extend(b"ping"),
        Command::Pick => data.extend(b"pick"),
        Command::Drag(paths) => {
            data.extend(b"drag");
            for p in paths {
                data.push(0);
                data.extend(p.as_os_str().as_bytes());
            }
        }
    }
    let mut s = UnixStream::connect(path()?)
        .map_err(|_| io::Error::other("the service is not running. Turn it off and on: omarchy plugin disable mulm.anydrop; omarchy plugin enable mulm.anydrop"))?;
    s.set_read_timeout(Some(Duration::from_secs(3)))?;
    s.write_all(&data)?;
    s.shutdown(Shutdown::Write)?;
    let mut answer = String::new();
    s.read_to_string(&mut answer)?;
    if answer == "ok" { Ok(()) } else { Err(io::Error::other(answer)) }
}

pub fn read_command(s: &mut UnixStream) -> io::Result<Command> {
    s.set_nonblocking(false)?;
    // Only our own command line tool talks here; a stalled peer must not hold up the daemon.
    s.set_read_timeout(Some(Duration::from_millis(200)))?;
    s.set_write_timeout(Some(Duration::from_millis(200)))?;
    let mut data = Vec::new();
    s.take(4 << 20).read_to_end(&mut data)?;
    parse(&data)
}

fn parse(data: &[u8]) -> io::Result<Command> {
    let mut words = data.split(|&b| b == 0);
    match words.next() {
        Some(b"ping") => Ok(Command::Ping),
        Some(b"pick") => Ok(Command::Pick),
        Some(b"drag") => {
            let paths: Vec<PathBuf> = words.map(|w| PathBuf::from(OsString::from_vec(w.to_vec()))).collect();
            if paths.is_empty() { Err(io::Error::other("no files given")) } else { Ok(Command::Drag(paths)) }
        }
        _ => Err(io::Error::other("unknown command")),
    }
}

/// sd_notify without the library. Does nothing outside systemd.
pub fn notify(state: &str) {
    let Some(target) = std::env::var_os("NOTIFY_SOCKET") else { return };
    let Ok(s) = UnixDatagram::unbound() else { return };
    let _ = match target.as_bytes().strip_prefix(b"@") {
        Some(name) => {
            use std::os::linux::net::SocketAddrExt;
            std::os::unix::net::SocketAddr::from_abstract_name(name).and_then(|a| s.send_to_addr(state.as_bytes(), &a))
        }
        None => s.send_to(state.as_bytes(), &target),
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_commands() {
        assert!(matches!(parse(b"pick"), Ok(Command::Pick)));
        assert!(parse(b"drag").is_err() && parse(b"").is_err() && parse(b"rm\0x").is_err());
        let Ok(Command::Drag(p)) = parse(b"drag\0/a b\0/c\n") else { panic!() };
        assert_eq!(p, [PathBuf::from("/a b"), PathBuf::from("/c\n")]);
    }
}
