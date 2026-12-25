#!/usr/bin/python3
"""Test partners made with GTK 3. `dnd3.py sink`: an X11 app (with GDK_BACKEND=x11) that takes files and logs keys.
`dnd3.py slow SECONDS TYPE=DATA...`: like a mail program, blocks for a while before it answers for text/uri-list."""
import sys
import time
import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, GLib, Gtk

log = lambda *a: print(*a, flush=True)
role = sys.argv[1]
GLib.set_prgname("test.src" if role == "slow" else "xsink")
Gdk.set_program_class(GLib.get_prgname())
w = Gtk.Window(title=role)
box = Gtk.EventBox()
box.add(Gtk.Label(label=role))
w.add(box)
if role == "slow":
    delay = float(sys.argv[2])
    data = dict(a.rsplit("=", 1) for a in sys.argv[3:])
    data = {k: v.encode().decode("unicode_escape").encode("latin1") for k, v in data.items()}

    def get(_, ctx, sel, info, t):
        mime = sel.get_target().name()
        if mime == "text/uri-list":
            log("busy")
            time.sleep(delay)
        sel.set(sel.get_target(), 8, data[mime])
        log("sent", mime)

    box.drag_source_set(Gdk.ModifierType.BUTTON1_MASK, [Gtk.TargetEntry.new(t, 0, 0) for t in data], Gdk.DragAction.COPY)
    box.connect("drag-data-get", get)
else:
    box.drag_dest_set(Gtk.DestDefaults.ALL, [Gtk.TargetEntry.new("text/uri-list", 0, 0)], Gdk.DragAction.COPY)
    box.connect("drag-data-received", lambda _, c, x, y, sel, i, t: log("files", *sel.get_uris()))
    w.connect("key-press-event", lambda _, e: log("key", Gdk.keyval_name(e.keyval)))
w.show_all()
Gtk.main()
