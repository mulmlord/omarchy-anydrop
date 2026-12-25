//! What anydrop adds to the desktop while it runs: its binds in Hyprland and its commands in ~/.local/bin.
//! Nothing is written to anyone's config, and everything is taken out again when the daemon stops.

use crate::hypr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Hyprland keeps the handles in this Lua global, so that a second call replaces the binds instead of adding to them.
/// A config reload clears both; the daemon then calls `binds` again.
const OUT: &str = "for _, b in ipairs(anydrop and anydrop.binds or {}) do pcall(b.remove, b) end\n";

/// The binds consume nothing: every click still reaches the window it was meant for.
const IN: &str = r#"
local rule = anydrop and anydrop.rule or hl.layer_rule({ match = { namespace = "^anydrop$" }, no_anim = true, animation = "none" })
rule:set_enabled(true)
anydrop = { rule = rule, binds = {} }
local function bind(...) table.insert(anydrop.binds, (assert(hl.bind(...), "no such key"))) end
-- With Ctrl or Shift held too (file managers use them for copy and move), but not Super: that moves windows.
for _, mods in ipairs({ "", "CTRL + ", "SHIFT + " }) do
  bind(mods .. "mouse:272", hl.dsp.event("anydrop:press"), { non_consuming = true, description = "anydrop: watch for drags" })
end
-- The release has to arrive no matter what changed during the hold: modifiers, submap, lock screen.
bind("mouse:272", hl.dsp.event("anydrop:release"), {
  release = true, non_consuming = true, transparent = true, ignore_mods = true,
  locked = true, submap_universal = true, dont_inhibit = true, description = "anydrop: drag ended",
})
"#;

const PICK: &str = "anydrop: drag files out of this terminal";

/// Puts the binds in, or back in. `key` opens the list of files; one that is in use already is left alone.
pub fn binds(key: Option<&str>) -> io::Result<()> {
    eval(&format!("{OUT}{IN}"))?;
    // A key that cannot be bound must not cost the drops.
    if let Some(key) = key
        && let Err(e) = bind_pick(key)
    {
        eprintln!("anydrop: no key for the list of files, check `pick = {key}` in ~/.config/anydrop/config: {e}");
    }
    Ok(())
}

fn bind_pick(key: &str) -> io::Result<()> {
    // It ends up in Lua code, so nothing but key names gets through.
    if !key.chars().all(|c| c.is_ascii_alphanumeric() || "+ _:".contains(c)) {
        return Err(io::Error::other("not a key name like SUPER + F9 or SUPER + slash"));
    }
    if let Some(by) = taken(key)? {
        return Err(io::Error::other(format!("used for \"{by}\" already")));
    }
    eval(&format!(
        "table.insert(anydrop.binds, (assert(hl.bind(\"{key}\", hl.dsp.event(\"anydrop:pick\"), {{ description = \"{PICK}\" }}), \"no such key\")))"
    ))
}

pub fn unbind() {
    let _ = eval(&format!("{OUT}if anydrop then anydrop.rule:set_enabled(false) anydrop.binds = {{}} end"));
}

fn eval(code: &str) -> io::Result<()> {
    let answer = hypr::request(&format!("/eval {code}"))?;
    if answer.trim() == "ok" { Ok(()) } else { Err(io::Error::other(format!("Hyprland did not take the binds: {}", answer.trim()))) }
}

/// Takes everything out again, if this process put it in: a second daemon that gives up must not disarm the first.
pub fn undo() {
    if EXE.get().is_some() {
        unlink();
        unbind();
    }
}

/// Whether the key for the list of files works; `None` if it is switched off.
pub fn pick_works(key: Option<&str>) -> Option<bool> {
    key.map(|_| all().is_ok_and(|binds| binds.iter().any(|b| b.description == PICK)))
}

#[derive(serde::Deserialize)]
struct Bind {
    modmask: u32,
    key: String,
    #[serde(default)]
    keycode: u32,
    #[serde(default)]
    submap: String,
    #[serde(default)]
    description: String,
}

fn all() -> io::Result<Vec<Bind>> {
    serde_json::from_str(&hypr::request("j/binds")?).map_err(|e| io::Error::other(format!("binds: {e}")))
}

/// What the key does already, if someone else bound it.
fn taken(key: &str) -> io::Result<Option<String>> {
    let binds = all()?;
    let (mask, name) = parse(key);
    let code = code(name);
    Ok(binds
        .into_iter()
        .filter(|b| b.modmask == mask && b.submap.is_empty() && b.description != PICK)
        .find(|b| b.key.eq_ignore_ascii_case(name) || code == Some(b.keycode))
        .map(|b| b.description))
}

/// "SUPER + ALT + V" as Hyprland lists it: a bit for each modifier, and the key.
fn parse(key: &str) -> (u32, &str) {
    let mut words: Vec<&str> = key.split('+').map(str::trim).collect();
    let name = words.pop().unwrap_or("");
    let bit = |m: &&str| match m.to_ascii_uppercase().as_str() {
        "SHIFT" => 1,
        "CTRL" | "CONTROL" => 4,
        "ALT" | "MOD1" => 8,
        "SUPER" | "WIN" | "MOD4" | "LOGO" => 64,
        _ => 0,
    };
    (words.iter().map(bit).fold(0, |a, b| a | b), name)
}

/// Omarchy binds the number row by position, which Hyprland lists without a name.
fn code(name: &str) -> Option<u32> {
    let name = name.to_ascii_lowercase();
    if let Some(code) = name.strip_prefix("code:") {
        return code.parse().ok();
    }
    ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"].iter().position(|k| *k == name).map(|i| i as u32 + 10)
}

fn bin() -> PathBuf {
    crate::files::home().join(".local/bin")
}

/// Where this program is. Asked once: after `omarchy plugin remove` the kernel's answer ends in " (deleted)".
static EXE: OnceLock<PathBuf> = OnceLock::new();

/// Makes `anydrop` and `drag` work in terminals, unless there are other commands of that name.
pub fn link() {
    let Ok(exe) = std::env::current_exe() else { return };
    let path = std::env::var_os("PATH").unwrap_or_default();
    link_in(&bin(), EXE.get_or_init(|| exe), &std::env::split_paths(&path).collect::<Vec<_>>());
}

pub fn unlink() {
    if let Some(exe) = EXE.get().cloned().or_else(|| std::env::current_exe().ok()) {
        unlink_in(&bin(), &exe);
    }
}

const NAMES: [&str; 2] = ["anydrop", "drag"];

/// A link to this program, or to a copy of it that was here before: never someone else's command.
fn ours(p: &Path, exe: &Path) -> bool {
    let Ok(t) = std::fs::read_link(p) else { return false };
    let text = t.to_string_lossy();
    t == exe || t.is_absolute() && t.ends_with("anydrop") && (!t.exists() || text.contains("/omarchy/plugins/mulm.anydrop/") || text.contains("/.cache/anydrop/"))
}

fn link_in(dir: &Path, exe: &Path, path: &[PathBuf]) {
    for name in NAMES {
        let link = dir.join(name);
        let other = path.iter().map(|d| d.join(name)).chain([link.clone()]).find(|p| p.symlink_metadata().is_ok() && !ours(p, exe));
        if let Some(other) = other {
            eprintln!("anydrop: there is another command called {name}: {}", other.display());
            continue;
        }
        let _ = std::fs::remove_file(&link);
        if let Err(e) = std::fs::create_dir_all(dir).and_then(|()| std::os::unix::fs::symlink(exe, &link)) {
            eprintln!("anydrop: {}: {e}", link.display());
        }
    }
}

fn unlink_in(dir: &Path, exe: &Path) {
    for link in NAMES.map(|n| dir.join(n)) {
        if std::fs::read_link(&link).is_ok_and(|t| t == exe) {
            let _ = std::fs::remove_file(link);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn keys_as_hyprland_lists_them() {
        assert_eq!(parse("SUPER + ALT + V"), (72, "V"));
        assert_eq!(parse("ctrl+shift+F9"), (5, "F9"));
        assert_eq!(parse("F9"), (0, "F9"));
        assert_eq!((code("1"), code("0"), code("code:61"), code("V")), (Some(10), Some(19), Some(61), None));
    }

    #[test]
    fn links_never_replace_other_commands() {
        let t = std::env::temp_dir().join(format!("anydrop-links-{}", std::process::id()));
        let (dir, other) = (t.join("bin"), t.join("other"));
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&other).unwrap();
        let exe = t.join("plugin/anydrop");
        let path = [dir.clone(), other.clone()];
        link_in(&dir, &exe, &path);
        assert!(NAMES.iter().all(|n| fs::read_link(dir.join(n)).unwrap() == exe));
        // an older copy that is gone by now
        let moved = t.join("elsewhere/anydrop");
        link_in(&dir, &moved, &path);
        assert_eq!(fs::read_link(dir.join("drag")).unwrap(), moved);
        unlink_in(&dir, &exe);
        assert!(dir.join("drag").symlink_metadata().is_ok(), "not the one it made");
        unlink_in(&dir, &moved);
        assert!(NAMES.iter().all(|n| dir.join(n).symlink_metadata().is_err()));
        // someone else's link to a program that happens to have the same name
        fs::write(other.join("anydrop"), "theirs").unwrap();
        std::os::unix::fs::symlink(other.join("anydrop"), dir.join("anydrop")).unwrap();
        link_in(&dir, &exe, &[dir.clone()]);
        unlink_in(&dir, &exe);
        assert_eq!(fs::read_link(dir.join("anydrop")).unwrap(), other.join("anydrop"));
        fs::remove_file(dir.join("anydrop")).unwrap();
        // someone else's commands, in the same folder and further down the path
        fs::write(dir.join("anydrop"), "mine").unwrap();
        fs::write(other.join("drag"), "mine too").unwrap();
        link_in(&dir, &exe, &path);
        assert_eq!(fs::read_to_string(dir.join("anydrop")).unwrap(), "mine");
        assert!(dir.join("drag").symlink_metadata().is_err());
        fs::remove_dir_all(t).unwrap();
    }
}
