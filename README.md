# Anydrop for Omarchy

An [Omarchy](https://omarchy.org) plugin. Drag a file from any app onto a terminal, and it is saved in the folder that
terminal is in. Drag files out of a terminal into any app, or into another terminal.

It is tested with foot, and with tmux and herdr in it. Other terminals should work too, see [Limits](#limits).
It has no bar icon and nothing to set up.

## Install

    omarchy plugin add https://github.com/mulmlord/omarchy-anydrop.git --enable

The program for x86_64 comes with it. On other machines it is built when the plugin starts for the first time, which needs
Rust (`omarchy install dev-env rust`).

Update it with `omarchy plugin update mulm.anydrop`. Turn it off and on with `omarchy plugin disable mulm.anydrop` and `omarchy plugin enable mulm.anydrop`.

## Into a terminal

Start dragging: every visible terminal shows where the file would go. Let go over the one you want.
With tmux or herdr, each pane is its own target. The folder is the one the shell (or the program running in it) is in.
This works in all of Omarchy's layouts (tiling, floating, scrolling), with tabs, full screen, the scratchpad and the console,
and on several monitors, scaled or rotated. Where windows overlap, the one in front gets the file.

| You drag | You get |
|---|---|
| files or folders from a file manager, or a finished download | a copy |
| a picture from a web page | the original file (Chrome), or the original downloaded again (Firefox) |
| a link | what it points to, downloaded |
| selected text, a browser tab | nothing new: these work as before |

- **The name stays.** A file keeps the name it has; a download gets the one the website gives it.
- **"choose a name"**: drop the file on this button to name it yourself. It is saved at once, and a field opens with its name: type a new one, Enter. Esc keeps the old one, a click elsewhere takes what you typed. Several files share the name you type and get numbers. (Very small terminals and panes have no room for the buttons.)
- **Nothing is ever overwritten.** If the name is taken, the new file becomes `name (1).ext`. The same file dropped twice is recognised and not stored again.
- **"paste the path instead"**: the button in each target types the path (or address) into the terminal, which is what a drop did before.
- Files appear under their name only when they are complete.

In the name field, an extension you leave out is added again (`cat` becomes `cat.jpg`); the line below the field shows the
result. End the name with a dot to do without one.

## Out of a terminal

- **Double-click a file name.** A small handle with the name appears next to it; drag that. (Not inside tmux or herdr.)
- **`drag FILE...`** shows the files next to the pointer, ready to be dragged.
- **Super + Alt + V** lists the files of the terminal under the pointer, newest first. Type to filter, click to select several, drag, Esc closes.

## The shelf

During a drag, a shelf shows at the outer edge of the screen, halfway up; it opens when you drag over a terminal or to that edge. What you drop there is kept as a file you can drag on,
into any app, on any workspace. Files on disk stay where they are; web content is saved in Downloads.

## Settings

Lines in `~/.config/anydrop/config`. They apply from the next click on:

    chip = off           # no handle after double-clicking a file name
    shelf = off          # no shelf
    pick = SUPER + F9    # another key for the list of files, or off

If the key is in use already, it stays with its owner, and the list has no key until you set another one.

## What it adds to your system

Only while it is enabled, and without touching your config files:

- the service `anydrop.service`, a transient systemd user unit
- five binds in the running Hyprland: button pressed (three), button released, and the key above. The mouse binds take no click away from any window.
- the commands `anydrop` and `drag` as links in `~/.local/bin`, unless you have others of that name

## Remove

    omarchy plugin remove mulm.anydrop

What stays: your settings in `~/.config/anydrop`, if you made any, and `~/.cache/anydrop`, if the program had to be built on your machine.

## Limits

- Needs Omarchy with shell plugins and Hyprland's Lua config.
- Alacritty, kitty, Ghostty and others are recognised, but not tested. If one of them has several tabs, splits or windows in one
  process, the target may say that it cannot tell the folder; nothing is saved then. tmux or herdr in it avoids that.
- Apps that run through XWayland (X11) can take files, but drags that start in them never reach Wayland apps or anydrop. That is how Hyprland works.
- In an ssh or container session the file is saved on this computer, in the folder the session was started from. The target says so in red.
- A drag that takes less than about a tenth of a second from press to drop can be too fast; the terminal then pastes the path.

## How it works

Hyprland tells the service when the left button goes down and up, without taking the click away from anyone.
If the pointer moves while the button is held, the service puts an invisible surface over each visible terminal. Ordinary
mouse use never touches these: Hyprland sends it to the window where the press began. Only a real drag enters them, and then
they turn visible. After the release they are gone. If the service crashes, its surfaces vanish with it; if it hangs,
systemd restarts it after 6 seconds.

    Service.qml    the plugin: starts and stops the service
    run            starts the program as a systemd unit; builds it first if the one in bin/ does not run here
    src/app.rs     the service: surfaces, drags, cards
    src/hook.rs    the binds and the commands
    src/term.rs    which pane is where, and its folder
    src/offer.rs   what an app offers, and what to ask it for
    src/store.rs   saving without overwriting
    src/name.rs    the field for a name, and what becomes of what you type

Trouble: `anydrop status` (also lists the folder it sees for each terminal), `journalctl --user -t anydrop`. If it is not
running, turn the plugin off and on.

Tests: `cargo test`, and `tests/e2e.py`, which drags between real apps in throwaway compositors, away from your desktop
(`NEST_RENDER=/dev/dri/renderD...` picks the GPU).

`./install` builds the program from this folder and installs that copy; take out a version that came from git first
(`omarchy plugin remove mulm.anydrop`). After changing the program, raise the version in `Cargo.toml` and `manifest.json`: that is what makes an update restart it.

## License

MIT. The libraries built into the program in `bin/` have their own notices, in `THIRD-PARTY-LICENSES`.
