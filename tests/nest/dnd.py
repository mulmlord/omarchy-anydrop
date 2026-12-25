#!/usr/bin/python3
"""Test partner for drags. `dnd.py source TYPE=DATA...` offers data, `dnd.py sink` accepts files. Logs to stdout."""
import sys
import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
from gi.repository import Gdk, Gio, GLib, Gtk

role, args = sys.argv[1], sys.argv[2:]
app_id = {"source": "src", "sink": "sink"}[role]
GLib.set_prgname(app_id)


def log(*a):
    print(*a, flush=True)


def source(label):
    drag = Gtk.DragSource(actions=Gdk.DragAction.COPY | Gdk.DragAction.MOVE)

    def prepare(*_):
        parts = []
        for a in args:
            mime, data = a.rsplit("=", 1)
            data = open(data[1:], "rb").read() if data.startswith("@") else data.encode().decode("unicode_escape").encode("latin1")
            parts.append(Gdk.ContentProvider.new_for_bytes(mime, GLib.Bytes.new(data)))
        return Gdk.ContentProvider.new_union(parts)

    drag.connect("prepare", prepare)
    drag.connect("drag-begin", lambda *_: log("begin"))
    drag.connect("drag-end", lambda *_: log("end"))
    drag.connect("drag-cancel", lambda s, d, r: log("cancel", r.value_nick))
    label.add_controller(drag)


def sink(label):
    # Gtk.DropTarget with Gdk.FileList refuses every drop when no portal is running, so read the list by hand.
    drop = Gtk.DropTargetAsync.new(Gdk.ContentFormats.parse("text/uri-list"), Gdk.DragAction.COPY)
    # The compositor proposes "move" until a target has answered, which the default handlers take for a mismatch.
    drop.connect("accept", lambda t, d: d.get_formats().contain_mime_type("text/uri-list"))
    drop.connect("drag-enter", lambda *_: Gdk.DragAction.COPY)
    drop.connect("drag-motion", lambda *_: Gdk.DragAction.COPY)

    def read(stream, result, d):
        uris = stream.read_bytes_finish(result).get_data().decode().split()
        log("files", *[Gio.File.new_for_uri(u).get_path() for u in uris])
        d.finish(Gdk.DragAction.COPY)

    def dropped(t, d, x, y):
        d.read_async(["text/uri-list"], 0, None, lambda d, r: d.read_finish(r)[0].read_bytes_async(1 << 16, 0, None, read, d))
        return True

    drop.connect("drop", dropped)
    label.add_controller(drop)
    click = Gtk.GestureClick()
    click.connect("pressed", lambda *_: log("click"))
    label.add_controller(click)


def activate(app):
    w = Gtk.ApplicationWindow(application=app, title=app_id)
    label = Gtk.Label(label=role)
    w.set_child(label)
    {"source": source, "sink": sink}[role](label)
    w.present()


app = Gtk.Application(application_id="test." + app_id, flags=Gio.ApplicationFlags.NON_UNIQUE)
app.connect("activate", activate)
app.run([])
