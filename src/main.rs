mod app;
mod card;
mod clip;
mod conf;
mod ctl;
mod draw;
mod files;
mod geom;
mod hook;
mod hypr;
mod name;
mod offer;
mod store;
mod term;
mod theme;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "anydrop - drop files from any app onto a terminal's folder, and drag files out of terminals

  anydrop daemon        run the service (normally started by the Omarchy plugin)
  anydrop drag FILE...  show the files next to the pointer, ready to be dragged into any app
  anydrop pick          list the files of the terminal under the pointer, ready to be dragged
  anydrop status        check that the service is running, and list the folders it sees
  anydrop version";

fn main() -> ExitCode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    // Installed as `drag`, it takes file names right away.
    let as_drag = std::env::args_os().next().is_some_and(|a| PathBuf::from(a).file_name().is_some_and(|n| n == "drag"));
    let (cmd, rest) = match args.split_first() {
        _ if as_drag => ("drag".to_owned(), &args[..]),
        Some((c, r)) => (c.to_string_lossy().into_owned(), r),
        None => (String::new(), &args[..]),
    };
    let result = match cmd.as_str() {
        "daemon" => {
            store::clean_up_on_exit();
            let result = app::run().map_err(|e| e.to_string());
            store::remove_unfinished();
            hook::undo();
            result
        }
        "drag" if !rest.is_empty() => drag(rest),
        "pick" => ctl::send(&ctl::Command::Pick).map_err(|e| e.to_string()),
        "status" => ctl::send(&ctl::Command::Ping).map(|()| status()).map_err(|e| e.to_string()),
        // For systemd, after a daemon that could not do it itself.
        "clean-up" if ctl::send(&ctl::Command::Ping).is_ok() => Err("still running".into()),
        "clean-up" => {
            hook::unlink();
            hook::unbind();
            Ok(())
        }
        "version" | "--version" => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("anydrop: {e}");
            ExitCode::FAILURE
        }
    }
}

fn status() {
    let mut text = "anydrop is running\n".to_owned();
    let key = conf::Conf::load().pick;
    match hook::pick_works(key.as_deref()) {
        Some(true) => text += &format!("  {} lists the files of a terminal\n", key.unwrap_or_default()),
        Some(false) => text += "  the key for the list of files does not work, see: journalctl --user -t anydrop\n",
        None => {}
    }
    let screen = hypr::Screen::read().unwrap_or(hypr::Screen { clients: vec![], monitors: vec![] });
    for w in screen.clients.iter().filter(|w| term::is_terminal(w.pid)) {
        let scale = screen.monitors.iter().find(|m| m.id == w.monitor).map_or(1.0, |m| m.scale);
        for p in term::panes(w.pid, (w.size[0], w.size[1]), scale) {
            let dir = p.dir.map_or("unknown folder".into(), |d| files::tilde(&d));
            text += &format!("  workspace {}: {dir}{}\n", w.workspace.name, p.note.map_or(String::new(), |n| format!("  ({n})")));
        }
    }
    let _ = std::io::Write::write_all(&mut std::io::stdout(), text.as_bytes());
}

fn drag(names: &[std::ffi::OsString]) -> Result<(), String> {
    let mut paths = vec![];
    for n in names {
        let p = std::path::absolute(n).map_err(|e| e.to_string())?;
        p.symlink_metadata().map_err(|e| format!("{}: {e}", n.to_string_lossy()))?;
        paths.push(p);
    }
    ctl::send(&ctl::Command::Drag(paths)).map_err(|e| e.to_string())
}
