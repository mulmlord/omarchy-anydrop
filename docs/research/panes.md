# panes: folder and pane rectangle under a pointer (research notes)
Nest names panes, panes2. Scratch scripts in the session scratchpad/panes (throwaway). M = measured, D = docs/source only.

## 1. foot pixel -> cell  (M, SGR-pixel mouse reports `CSI ?1003h ?1016h` + TIOCGWINSZ, foot 1.28, pad=14x14)
- Hyprland `at`/`size` = surface of foot only: border (tested 2 and 10 px) and group bar (21 px, moves `at.y`) lie outside. No CSD in Hyprland.
- TIOCGWINSZ xpixel/ypixel = cols*cellw / rows*cellh exactly, physical px, no padding. Scale 1: cell 7x17. Scale 1.6: 12x26 (NOT 7*1.6).
- Grid origin inside the window: 14 px at scale 1, 22 px physical at scale 1.6 (14*1.6=22.4). Same for floating, tiled, maximized, fullscreen.
  All left-over pixels go right/bottom (man foot.ini: without `center*` keyword the grid is anchored top left. With no `pad` line
  the default is `0x0 center-when-maximized-and-fullscreen`, D).
- col = floor(((px-at.x)*scale - pad)/ (xpixel/cols)), row likewise, clamp to 0..cols-1 / 0..rows-1.
- Examples: size 503x477 s1 -> 67x26 cells, leftover 6x7; s1.6 -> 63x27, phys 805x763, leftover ~4x16.
## 2. Foreground process  (M, scripts fg.py + t3.sh, plain bash children; /proc/<shell>/stat field 8 = tpgid)
Shell = the child of foot whose sid == own pid (`/proc/<foot>/task/<foot>/children`). fd/0 -> /dev/pts/N. Leader = pid tpgid.
| case | leader (comm) | leader cwd |
|---|---|---|
| idle bash (also with background job or stopped less) | bash = shell | shell cwd, follows cd |
| nvim, then `:cd sub` | nvim (pid that the shell started) | follows :cd |
| yazi | yazi | follows navigation live (work -> work/sub/deep), shell stays |
| python os.chdir('/') | python3 | / (program's own chdir) |
| script wrapper that chdirs /tmp -> `bash -c "cd sub; sleep"` | wrap (script name; exe python3.14) | /tmp; child in the same pgrp has its own cwd |
| nested bash | inner bash | inner cwd |
| subshell / `sh -c 'cd sub; sleep'` | sleep | sub |
| pipe a|b | first process | same |
| `ssh` symlink to sleep | comm=ssh, exe=/usr/bin/sleep (comm = name it was called by) | local cwd |
| cwd removed | bash | readlink ends in " (deleted)" |
| symlinked dir | bash | resolved path (not $PWD) |
nvim --clean needs -n in tests: a killed nvim leaves a swap file and the next one stops at "-- More --".
- /proc/<root pid>/cwd -> PermissionError(EACCES) while stat, cmdline, comm stay readable (M on pid 1; sudo itself NOT run).
- A wrapper script around a TUI can be the leader on the foot/herdr pty and run the real program in its OWN pty+session
  (child: sid==pid, other tty) (M, read-only /proc). Same shape: `script`, sudo with use_pty (D).
- foot --server: every window has the server's pid, app class "footclient"; shells are children of the server. No field links them
  (title, tag, environ: nothing). BUT sorting windows by `stableId` and shells by start time gives the same order, still true after window 2 of 4
  was closed (M; TIOCGWINSZ rows/cols matched each expected size: 129x59,129x28,129x28). Use order + winsize check, else refuse.
## 3. tmux (M, user's config, status top)
- leader comm "tmux: client", exe /usr/bin/tmux; its fd 0 = the foot pty; server comm "tmux: server".
- The client<->server socket is a u_str ESTAB pair WITHOUT a path in ss -xan for the client that started the server => peer path cannot identify the server.
  Works: try each socket, `tmux -S SOCK list-clients -F '#{client_pid}|...'`, pick the one listing the client pid.
- list-clients + list-panes in one call ~3 ms.
- pane_left/top are window coordinates WITHOUT status lines; status top: screen_row = pane_top + status_lines (status: off=0, on=1, 2..5).
- Zoom: hidden panes keep their old rects and overlap: only pane_active=1 counts when window_zoomed_flag=1.
- pane-border-status top moves pane_top by 1; pane-scrollbars shrink pane_width. Borders = 1 cell between panes, in no pane.
- OSC 7 lands in #{pane_path} = file://remotebox/srv/data (pane_current_path unaffected): host != own hostname => remote.
## 4. herdr (M so far, user's config, one own server in the nest)
- leader comm "herdr" exe /usr/bin/herdr. Its server is found by the socket: ss -xan peer of a client fd has path `<cfgdir>/herdr-client.sock`; API socket = `herdr.sock` beside it.
- `herdr pane layout` / `session.snapshot`.layouts: area{x,y,width,height}, panes[].{pane_id,focused,rect{x,y,width,height}}, zoomed, focused_pane_id, tab_id. Cells, relative to the
  pane area (area.x=y=0), sidebar and tab bar NOT included. Screenshot: col0 = cols - area.width (32 sidebar open, 4 collapsed), row0 = rows - area.height (1 = tab bar).
  rect includes the 1-cell divider (left/top column of the right/lower pane). zoomed=true keeps the old rects: use focused_pane_id over the whole area.
- One call over herdr.sock (newline-terminated JSON `{"id":"1","method":"session.snapshot","params":{}}`, one request per connection used): median 0.4 ms, pane.layout 0.2, pane.process_info 0.3; one ping outlier 100 ms. CLI ~3-10 ms.
- result.snapshot: focused_workspace_id/focused_tab_id/focused_pane_id, workspaces[].{workspace_id,label,active_tab_id}, tabs[], panes[].{pane_id,tab_id,cwd,foreground_cwd,terminal_title}, layouts[] (all tabs).
- SEVERAL CLIENTS on one server (3 tested): each shows its own workspace/tab. Snapshot has no client list: focused_* = the client that last got input
  (a click in client A flips focused_tab_id to A's tab), and area/rects of ALL layouts are for that client's size (106x44 <-> 260x58).
  Window titles (window_title token {workspace},{tab}; {pane} was empty) are written only to the active client; an inactive one keeps its last title, which still matches its view.
- pane foreground_cwd follows yazi navigation; = leader cwd (wrapper case gives /tmp). OSC 7 with foreign host is ignored/not exposed by herdr. pane.process_info.foreground_processes[].{pid,name,argv,cwd} + shell_pid shows "ssh".
- Named session: `herdr --session foo` -> <cfg>/sessions/foo/herdr-client.sock (+ herdr.sock beside it).
## 5. inserting text (M, raw-mode byte logger with ?2004h)
- tmux send-keys -l: plain bytes. `tmux load-buffer -b anydrop - ; paste-buffer -p -d -b anydrop -t %N`: ESC[200~...ESC[201~ (only if app asked for 2004; plain otherwise); LF becomes CR; works in copy mode too.
- herdr `pane.send_text`/CLI send-text: plain bytes. Socket `pane.send_input {"pane_id","text"}`: bracketed if the app asked for it, plain otherwise. <- use this.
- foot: `hyprctl dispatch "hl.dsp.focus({ window = 'address:0x..' })"` ok; wtype TEXT = plain bytes, lost the first character in 1 of 3 runs; clipboard + `wtype -M shift -k Insert -m shift` = bracketed, complete. hl.dsp.send_shortcut not testable in the nest (no keyboard). TIOCSTI disabled (sysctl 0).
## 6. name under pointer, double click (M)
- foot: PRIMARY = run between spaces and foot's word delimiters: full `my-file.name.txt`, `dir/sub/foo_bar-1.tar.gz`; `with space.txt`->space.txt, `report(1).pdf`->report, `a,b`->cut at comma, trailing `:12:` cut. Clipboard untouched.
- tmux (mouse on): DoubleClick1Pane -> copy-mode select-word, 0.3 s, copy: only fragments ("file" of my-file.name.txt) to tmux buffer + CLIPBOARD via OSC52 `ESC]52;;b64` (foot takes it only while the window has keyboard focus); PRIMARY untouched. Clobbers the clipboard.
- better in tmux: `capture-pane -p -t %N` row text (8 ms) and herdr `pane read --source visible`, take the row under the pointer and test candidates against the folder.
- herdr double click (needs copy_on_select default true): CLIPBOARD gets my-file.name.txt, dir/sub/foo_bar-1.tar.gz, space.txt, report, ünï-x.txt, /abs/path (cut at comma), `tree-file.rs:12` (keeps the colon). PRIMARY untouched. Clobbers clipboard.
- Earlier runs that showed "CLIP" for tmux had no keyboard in the nest (foot: "OSC52: client tried to write to clipboard data while window was unfocused").
## 7. End-to-end check of the algorithm (M, locate.py/ver.py: 80 pointer positions x {tmux,herdr} x {scale 1, 1.6}, 3 panes, 903x577 window)
Predicted pane + inner cell + cwd compared with SGR mouse reports logged by a program in each pane: all agree, except on border cells:
tmux border = no pane (2 positions still delivered to the left neighbour, "a"); herdr divider cell is inside the right/lower rect, but herdr sends its mouse events to the left/upper pane.
herdr inner cell = cell - rect.x - 1 when rect.x>0 (same for y).
Cost per lookup 6-9 ms (python, incl. ss and tmux processes), max 17. herdr snapshot 0.4-0.7 ms also when idle; twice the first call after a fresh start took ~100 ms / >50 ms (not reproduced in 100 calls).
Not measured: sudo, docker, real ssh, herdr --remote / machines, tmux window larger than client, tmux popups, other scales, nvim :lcd/autochdir.
## 8. Algorithm
1. shell = child of foot with sid==pid; >1 such child = foot --server: pair windows by stableId with shells by start time, verify winsize, else refuse.
2. rows,cols,xpix,ypix = TIOCGWINSZ(/proc/shell/fd/0, open O_NOCTTY|O_NONBLOCK); cw=xpix/cols; ch=ypix/rows; pad=trunc(14*scale) from foot.ini.
   col=clamp(floor(((px-at.x)*scale-pad)/cw)), row same. Cell -> logical: at + (pad + col*cw)/scale.
3. leader = tpgid of shell; by comm: "tmux: client" -> socket scan, list-clients by client_pid, minus status lines, list-panes -t SESSION_ID: ;
   "herdr" (argv without --remote) -> ss peer *.herdr-client.sock -> herdr.sock session.snapshot, col0=cols-area.width, row0=rows-area.height;
   otherwise whole window. Nested multiplexer in a pane: repeat with the pane's tty and rect (reasoned, not tested).
4. In the pane: any foreground pgrp member with comm/exe ssh, mosh-client, et, docker, podman, ... -> remote: refuse/ask, do not save silently.
5. folder = leader cwd; EACCES -> parents up to the shell cwd; " (deleted)" / not a directory / not writable -> show error or fallback folder.
