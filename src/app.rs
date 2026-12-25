//! The daemon: watches for drags, lays drop zones over terminals, and shows cards to drag files out of.
//!
//! Life of a drag: Hyprland reports "button pressed" (a bind from hook.rs). Once the pointer has moved, one
//! invisible layer surface is put over every visible terminal. Ordinary mouse use never notices them, because the
//! compositor keeps sending events to the window where the button went down. Only a real drag-and-drop enters them;
//! then they become visible and take the drop. On release they are removed.

use crate::card::{Card, CardKind, Press};
use crate::conf::Conf;
use crate::draw::{self, PaneView, Part};
use crate::geom::Rect;
use crate::hook;
use crate::hypr::{self, Monitor, Screen};
use crate::name::{Act, NameCard, Own, Wish};
use crate::offer::{self, Kind};
use crate::store::{self, Saved};
use crate::term::{self, Pane};
use crate::theme::Theme;
use crate::{clip, ctl, files};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState, Region};
use smithay_client_toolkit::data_device_manager::data_device::{DataDevice, DataDeviceHandler};
use smithay_client_toolkit::data_device_manager::data_offer::{DataOfferHandler, DragOffer};
use smithay_client_toolkit::data_device_manager::data_source::{DataSourceHandler, DragSource};
use smithay_client_toolkit::data_device_manager::{DataDeviceManagerState, WritePipe};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::channel::{self, Sender};
use smithay_client_toolkit::reexports::calloop::generic::Generic;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers};
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure,
};
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_compositor, delegate_data_device, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm, registry_handlers,
};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_data_device::WlDataDevice;
use wayland_client::protocol::wl_data_device_manager::DndAction;
use wayland_client::protocol::wl_data_source::WlDataSource;
use wayland_client::protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface::WlSurface};
use wayland_client::{Connection, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};

/// Layer namespace, also used by the no-animation rule in hook.rs.
const NAMESPACE: &str = "anydrop";
const BTN_LEFT: u32 = 0x110;
/// Pointer travel that turns a held button into a possible drag.
const DRAG_START: i32 = 8;
const POLL: Duration = Duration::from_millis(16);
/// How often the windows are checked for changes during a drag.
const RECHECK: Duration = Duration::from_millis(200);
/// Time after the release in which a drop may still arrive.
const DROP_GRACE: Duration = Duration::from_millis(250);

/// Results of work done on other threads.
pub enum Msg {
    Panes { zone: u64, panes: Vec<Pane> },
    /// What was dropped, and what it will probably be called.
    Read { zone: u64, items: io::Result<(Vec<store::Item>, Vec<Own>)> },
    /// The data takes its time: let go of the pointer first.
    EndDrag { zone: u64, name: Option<String> },
    Saved { zone: u64, kept: Kept },
    /// The files have the names the user has chosen, or an error says why not.
    Named { zone: u64, text: String, ok: bool },
    Paste { zone: u64, text: String },
    Card { kind: CardKind, dir: Option<PathBuf>, paths: Vec<PathBuf>, at: (i32, i32) },
}

/// The outcome of a drop.
pub struct Kept {
    saved: Vec<Saved>,
    /// What the saved files are called, in the same order.
    owns: Vec<Own>,
    errors: Vec<String>,
}

/// Who decides what the files of a drop are called.
#[derive(Default)]
enum Name {
    /// They keep the names they have.
    #[default]
    Own,
    /// The user is being asked. Once the files are saved they wait here.
    Asking(Option<Kept>),
    /// The user has answered while the files were still on their way.
    Chosen(Wish),
}

/// A layer surface with its place on screen.
pub struct Sheet {
    pub layer: LayerSurface,
    viewport: WpViewport,
    pub rect: Rect,
    scale: f64,
    configured: bool,
    /// The user has clicked elsewhere: gone to the eye, but it goes away only when the button is up again. Taking the
    /// keyboard from a surface makes Hyprland tell the app under the pointer that the button was released, and the
    /// drag that begins there would end at once.
    leaving: bool,
}

impl Drop for Sheet {
    fn drop(&mut self) {
        self.viewport.destroy();
    }
}

#[derive(PartialEq)]
enum Role {
    /// `at` is where the window was when this was laid.
    Terminal { pid: i32, window: String, at: Rect },
    /// Strip at the outer screen edge that turns anything into a file to drag on.
    Shelf,
}

enum Stage {
    /// Mapped but invisible: nobody knows yet whether this is a drag.
    Waiting,
    /// A drag with files is under way.
    Offered,
    /// Something was dropped here and is being read or saved.
    Working(String),
    Done(String, bool),
}

struct Zone {
    id: u64,
    role: Role,
    sheet: Sheet,
    /// The parts no other window covers, in surface coordinates.
    parts: Vec<Rect>,
    panes: Option<Vec<Pane>>,
    stage: Stage,
    /// Which pane the pointer is over, and which part of it.
    over: Option<(usize, Part)>,
    dropped_pane: Option<usize>,
    dropped_at: (f64, f64),
    name: Name,
}

/// Where a pane can be told to ask for a name.
fn name_button(p: &Pane) -> Option<Rect> {
    let cannot_save = p.dir.is_none() && p.note.is_some();
    draw::buttons(&p.rect).filter(|_| !cannot_save).and_then(|b| b.name)
}

impl Zone {
    fn panes(&self) -> Vec<Pane> {
        let whole = Rect::new(0, 0, self.sheet.rect.w, self.sheet.rect.h);
        self.panes.clone().unwrap_or_else(|| vec![Pane { rect: whole, dir: None, note: None }])
    }
    fn pane_at(&self, x: f64, y: f64) -> Option<usize> {
        term::nearest(&self.panes(), x, y).filter(|_| self.covers(x, y))
    }
    /// The paste button is never found here: it is a hole in this surface.
    fn part_at(&self, x: f64, y: f64) -> Option<(usize, Part)> {
        let n = self.pane_at(x, y)?;
        let on_name = self.role != Role::Shelf && name_button(&self.panes()[n]).is_some_and(|b| b.contains(x, y));
        Some((n, if on_name { Part::Name } else { Part::Save }))
    }
    /// Over the empty desktop Hyprland does not report a leave: motion and the drop still go to the last surface.
    fn covers(&self, x: f64, y: f64) -> bool {
        if self.role == Role::Shelf && !matches!(self.stage, Stage::Waiting) {
            return Rect::new(0, 0, self.sheet.rect.w, self.sheet.rect.h).contains(x, y); // the whole box is open now
        }
        self.parts.iter().any(|p| p.contains(x, y))
    }
}

/// The left button is down.
struct Hold {
    id: u64,
    start: (i32, i32),
}

struct Drag {
    kind: Kind,
    zone: Option<u64>,
    /// Pointer position in the zone's surface.
    at: (f64, f64),
}

/// A drop whose data is still being read; the compositor ignores clicks until this is finished.
struct Pending {
    zone: u64,
    offer: DragOffer,
    /// The pointer came back to one of our surfaces meanwhile. The toolkit then drops `offer`, and with it
    /// the only way to end this drag properly.
    reentered: bool,
}

/// The visible terminals: process, place, uncovered parts.
type Layout = Vec<(i32, Rect, Vec<Rect>)>;

pub struct App {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    viewporter: WpViewporter,
    data_devices: DataDeviceManagerState,
    device: Option<DataDevice>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pub clip: Option<clip::Watch>,
    pool: Option<SlotPool>,
    conn: Connection,
    qh: QueueHandle<App>,
    lh: LoopHandle<'static, App>,
    tx: Sender<Msg>,
    theme: Theme,
    conf: Conf,
    next_id: u64,
    hold: Option<Hold>,
    zones: Vec<Zone>,
    drag: Option<Drag>,
    pending: Option<Pending>,
    card: Option<(Card, Sheet)>,
    naming: Option<(NameCard, Sheet)>,
    mods: Modifiers,
    own_drag: Option<(DragSource, WlSurface, WpViewport, Vec<PathBuf>)>,
    /// Where and when the button last went down and up, to tie a new selection to a click.
    last_press: (i32, i32),
    last_release: Option<Instant>,
    /// What the zones were laid for; `None` before the pointer has moved.
    layout: Option<Layout>,
    failed: Option<String>,
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, queue) = registry_queue_init::<App>(&conn)?;
    let qh = queue.handle();
    let mut event_loop: EventLoop<'static, App> = EventLoop::try_new()?;
    let lh = event_loop.handle();
    WaylandSource::new(conn.clone(), queue).insert(lh.clone())?;

    let (tx, rx) = channel::channel();
    lh.insert_source(rx, |ev, _, app: &mut App| {
        if let channel::Event::Msg(m) = ev {
            app.message(m);
        }
    })?;

    let listener = ctl::listen()?;
    lh.insert_source(Generic::new(listener, Interest::READ, Mode::Level), |_, l, app| {
        while let Ok((s, _)) = l.accept() {
            app.command(s);
        }
        Ok(PostAction::Continue)
    })?;

    let mut buf = Vec::new();
    lh.insert_source(Generic::new(hypr::events()?, Interest::READ, Mode::Level), move |_, s, app| {
        let mut chunk = [0u8; 4096];
        loop {
            // SAFETY: the socket is only read, never closed or replaced.
            match unsafe { s.get_mut() }.read(&mut chunk) {
                Ok(0) => {
                    app.failed = Some("Hyprland closed its event socket".into());
                    return Ok(PostAction::Remove);
                }
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        while let Some(end) = buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buf.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            if let Some(what) = line.trim_end().strip_prefix(hypr::EVENT) {
                app.button(what);
            } else if line.starts_with(hypr::RELOADED) {
                app.bind_again();
            }
        }
        Ok(PostAction::Continue)
    })?;

    let mut app = App {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh)?,
        layer_shell: LayerShell::bind(&globals, &qh)?,
        shm: Shm::bind(&globals, &qh)?,
        viewporter: globals.bind(&qh, 1..=1, ())?,
        data_devices: DataDeviceManagerState::bind(&globals, &qh)?,
        device: None,
        pointer: None,
        keyboard: None,
        clip: clip::Watch::bind(&globals, &qh),
        pool: None,
        conn,
        qh,
        lh: lh.clone(),
        tx,
        theme: Theme::load(),
        conf: Conf::load(),
        next_id: 1,
        hold: None,
        zones: vec![],
        drag: None,
        pending: None,
        card: None,
        naming: None,
        mods: Modifiers::default(),
        own_drag: None,
        last_press: (0, 0),
        last_release: None,
        layout: None,
        failed: None,
    };

    // Loads the fonts now instead of in the middle of the first drag.
    draw::warm_up(&app.theme);

    // Seats that exist already are not announced through SeatHandler::new_seat.
    if let Some(seat) = app.seat_state.seats().next() {
        app.use_seat(&seat);
    }

    // One that died between a drop and its end left every click on the desktop dead.
    app.end_stuck_drag();

    hook::link();
    app.bind()?;

    // systemd restarts the daemon if it ever hangs, so that no surface can stay in the way.
    ctl::notify("READY=1");
    lh.insert_source(Timer::immediate(), |_, _, _| {
        ctl::notify("WATCHDOG=1");
        TimeoutAction::ToDuration(Duration::from_secs(1))
    })?;

    while app.failed.is_none() {
        event_loop.dispatch(None, &mut app)?;
    }
    Err(app.failed.unwrap().into())
}

impl App {
    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// Starting a drag of our own replaces the one that hangs in the compositor, and ours ends at once.
    fn end_stuck_drag(&self) {
        let Some(device) = &self.device else { return };
        let source = self.data_devices.create_drag_and_drop_source(&self.qh, [offer::URI_LIST], DndAction::Copy);
        let surface = self.compositor.create_surface(&self.qh);
        source.start_drag(device, &surface, None, 0);
        drop(source);
        surface.destroy();
        let _ = self.conn.flush();
    }

    fn use_seat(&mut self, seat: &wl_seat::WlSeat) {
        if self.device.is_none() {
            self.device = Some(self.data_devices.get_data_device(&self.qh, seat));
            if let Some(c) = &mut self.clip {
                c.watch(seat, &self.qh);
            }
        }
    }

    fn after(&self, d: Duration, f: impl FnOnce(&mut App) + 'static) {
        let mut f = Some(f);
        let _ = self.lh.insert_source(Timer::from_duration(d), move |_, _, app: &mut App| {
            if let Some(f) = f.take() {
                f(app);
            }
            TimeoutAction::Drop
        });
    }

    // ---- surfaces -------------------------------------------------------------------------------------------------

    fn open_sheet(&self, mon: &Monitor, rect: Rect, keyboard: KeyboardInteractivity) -> Option<Sheet> {
        let output = self.output_state.outputs().find(|o| {
            self.output_state.info(o).and_then(|i| i.name).is_some_and(|n| n == mon.name)
        })?;
        let surface = self.compositor.create_surface(&self.qh);
        let viewport = self.viewporter.get_viewport(&surface, &self.qh, ());
        let layer = self.layer_shell.create_layer_surface(&self.qh, surface, Layer::Overlay, Some(NAMESPACE), Some(&output));
        let area = mon.rect();
        layer.set_anchor(Anchor::TOP | Anchor::LEFT);
        layer.set_margin(rect.y - area.y, 0, 0, rect.x - area.x);
        layer.set_size(rect.w as u32, rect.h as u32);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(keyboard);
        Some(Sheet { layer, viewport, rect, scale: mon.scale.max(1.0), configured: false, leaving: false })
    }

    fn set_region(&self, surface: &WlSurface, rects: &[Rect]) {
        if let Ok(region) = Region::new(&self.compositor) {
            for r in rects {
                region.add(r.x, r.y, r.w, r.h);
            }
            surface.set_input_region(Some(region.wl_region()));
        }
    }

    /// Paints and commits. `None` attaches a single transparent pixel: mapped, but nothing to see.
    fn paint(&mut self, surface: &WlSurface, viewport: &WpViewport, size: (i32, i32), scale: f64, f: Option<&dyn Fn(&cairo::Context)>) {
        let (w, h) = size;
        let (bw, bh) = if f.is_some() { ((w as f64 * scale).ceil() as i32, (h as f64 * scale).ceil() as i32) } else { (1, 1) };
        if self.pool.is_none() {
            self.pool = SlotPool::new((bw * bh * 4) as usize, &self.shm).map_err(|e| eprintln!("anydrop: no shared memory: {e}")).ok();
        }
        let Some(pool) = self.pool.as_mut() else { return };
        let (buffer, canvas) = match pool.create_buffer(bw, bh, bw * 4, wl_shm::Format::Argb8888) {
            Ok(b) => b,
            Err(e) => return eprintln!("anydrop: cannot create a buffer: {e}"),
        };
        canvas.fill(0);
        if let Some(f) = f {
            // SAFETY: the canvas outlives the cairo surface, which is dropped before the buffer is attached.
            let image = unsafe {
                cairo::ImageSurface::create_for_data_unsafe(canvas.as_mut_ptr(), cairo::Format::ARgb32, bw, bh, bw * 4)
            };
            let Ok(image) = image else { return };
            if let Ok(cx) = cairo::Context::new(&image) {
                cx.scale(bw as f64 / w as f64, bh as f64 / h as f64);
                f(&cx);
            }
            image.flush();
        }
        viewport.set_destination(w, h);
        if buffer.attach_to(surface).is_ok() {
            surface.damage_buffer(0, 0, bw, bh);
            surface.commit();
        }
    }

    fn free_memory(&mut self) {
        if self.zones.is_empty() && self.card.is_none() && self.naming.is_none() && self.own_drag.is_none() {
            self.pool = None;
        }
    }

    // ---- watching for drags ---------------------------------------------------------------------------------------

    fn button(&mut self, what: &str) {
        match what {
            "press" => self.press(),
            "release" => self.release(),
            "pick" => self.pick(),
            _ => {}
        }
    }

    fn bind(&self) -> io::Result<()> {
        hook::binds(self.conf.pick.as_deref())
    }

    /// After a config reload. Without the binds nothing works, so it tries until Hyprland takes them.
    fn bind_again(&mut self) {
        if let Err(e) = self.bind() {
            eprintln!("anydrop: {e}");
            self.after(Duration::from_secs(1), App::bind_again);
        }
    }

    fn press(&mut self) {
        // Changed settings apply from the next click on.
        let conf = Conf::load();
        if conf != self.conf {
            self.conf = conf;
            if let Err(e) = self.bind() {
                eprintln!("anydrop: {e}");
            }
        }
        let Ok(at) = hypr::cursor() else { return };
        self.last_press = at;
        if let Some((_, sheet)) = &mut self.naming {
            if sheet.rect.contains(at.0 as f64, at.1 as f64) {
                return; // nothing can be dragged out of this one
            }
            sheet.leaving = true;
            self.show_naming();
        }
        self.drop_idle_zones();
        if let Some((card, sheet)) = &mut self.card
            && card.kind != CardKind::Shelf
            && !sheet.rect.contains(at.0 as f64, at.1 as f64)
        {
            sheet.leaving = true;
            self.show_card();
        }
        if let Some(c) = &mut self.clip {
            c.forget();
        }
        self.layout = None;
        let id = self.id();
        self.hold = Some(Hold { id, start: at });
        let _ = self.lh.insert_source(Timer::from_duration(POLL), move |_, _, app: &mut App| {
            let Some(hold) = app.hold.as_ref().filter(|h| h.id == id) else { return TimeoutAction::Drop };
            let start = hold.start;
            match hypr::cursor() {
                Ok((x, y)) if app.layout.is_none() && (x - start.0).abs().max((y - start.1).abs()) < DRAG_START => TimeoutAction::ToDuration(POLL),
                Ok(_) => match app.lay_zones(start) {
                    // Windows may open, close or move and workspaces change during a drag.
                    Ok(true) => TimeoutAction::ToDuration(RECHECK),
                    Ok(false) => TimeoutAction::Drop,
                    Err(e) => {
                        eprintln!("anydrop: {e}");
                        TimeoutAction::Drop
                    }
                },
                Err(_) => TimeoutAction::Drop,
            }
        });
    }

    fn release(&mut self) {
        // Without a press of our own (Super held, title bar) a selection has nothing to do with this release.
        self.last_release = self.hold.take().map(|_| Instant::now());
        if self.naming.as_ref().is_some_and(|(_, s)| s.leaving) {
            self.end_naming(true);
        }
        if self.card.as_ref().is_some_and(|(_, s)| s.leaving) {
            self.close_card();
        }
        if let Some((source, ..)) = &self.own_drag {
            // Drops on X11 windows are never confirmed. Leave the target time to read, then assume it worked.
            let source = source.inner().clone();
            self.after(Duration::from_secs(5), move |app| {
                if app.own_drag.as_ref().is_some_and(|(s, ..)| *s.inner() == source) {
                    app.drag_over(true);
                }
            });
        }
        if self.conf.chip {
            self.look_at_selection();
        }
        if !self.zones.is_empty() {
            let id = self.next_id;
            // The drop itself may still be on its way over the other socket.
            self.after(DROP_GRACE, move |app| {
                if app.next_id == id || app.hold.is_none() {
                    app.drop_idle_zones();
                }
            });
        }
    }

    /// Removes every zone that is not busy with a drop.
    fn drop_idle_zones(&mut self) {
        let busy = self.pending.as_ref().map(|p| p.zone);
        self.zones.retain(|z| Some(z.id) == busy || matches!(z.stage, Stage::Working(_) | Stage::Done(..)));
        if self.pending.is_none() {
            self.drag = None;
        }
        self.free_memory();
    }

    /// Covers the visible terminals, again if they have changed. False if this is no drag we care about.
    fn lay_zones(&mut self, start: (i32, i32)) -> io::Result<bool> {
        if self.pending.is_some() {
            return Ok(true); // a surface under the pointer would now take over the drag that is just ending
        }
        let screen = Screen::read()?;
        let visible = screen.visible(|c| term::is_terminal(c.pid));
        let layout: Layout = visible.iter().map(|v| (v.client.pid, v.client.rect(), v.parts.clone())).collect();
        let again = self.layout.is_some();
        if self.layout.as_ref() == Some(&layout) {
            return Ok(true);
        }
        let on_card = self.card.as_ref().is_some_and(|(_, s)| s.rect.contains(start.0 as f64, start.1 as f64));
        if !again && !on_card && let Some(w) = screen.window_at(start.0, start.1) {
            // Terminals cannot start drags, so this is a text selection. Games hold the button all the time.
            if term::is_terminal(w.pid) || w.class.starts_with("steam_app_") {
                return Ok(false);
            }
        }
        self.layout = Some(layout);
        if again {
            self.zones.retain(|z| z.role == Role::Shelf || matches!(z.stage, Stage::Working(_) | Stage::Done(..)));
        }
        self.theme = Theme::load();
        for v in visible {
            let rect = v.client.rect().intersect(&v.monitor.rect());
            let parts = v.parts.iter().map(|p| p.shift(-rect.x, -rect.y)).collect();
            let offset = (rect.x - v.client.at[0], rect.y - v.client.at[1]);
            let (pid, size, scale) = (v.client.pid, (v.client.size[0], v.client.size[1]), v.monitor.scale);
            if let Some(zone) = self.open_zone(&v.monitor, rect, parts, Role::Terminal { pid, window: v.client.address.clone(), at: v.client.rect() }) {
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let mut panes = term::panes(pid, size, scale);
                    panes.iter_mut().for_each(|p| p.rect = p.rect.shift(-offset.0, -offset.1));
                    let _ = tx.send(Msg::Panes { zone, panes });
                });
            }
        }
        if self.conf.shelf && !again {
            for m in &screen.monitors {
                if let Some((rect, edge)) = shelf_place(m, &screen.monitors) {
                    self.open_zone(m, rect, vec![edge], Role::Shelf);
                }
            }
        }
        Ok(true)
    }

    fn open_zone(&mut self, mon: &Monitor, rect: Rect, parts: Vec<Rect>, role: Role) -> Option<u64> {
        let sheet = self.open_sheet(mon, rect, KeyboardInteractivity::None)?;
        self.set_region(sheet.layer.wl_surface(), &parts);
        sheet.layer.commit();
        let id = self.id();
        self.zones.push(Zone {
            id,
            role,
            sheet,
            parts,
            panes: None,
            stage: if self.drag.is_some() { Stage::Offered } else { Stage::Waiting },
            over: None,
            dropped_pane: None,
            dropped_at: (0.0, 0.0),
            name: Name::Own,
        });
        Some(id)
    }

    fn zone(&self, id: u64) -> Option<usize> {
        self.zones.iter().position(|z| z.id == id)
    }

    fn zone_of(&self, surface: &WlSurface) -> Option<usize> {
        self.zones.iter().position(|z| z.sheet.layer.wl_surface() == surface)
    }

    /// While something is offered, the paste buttons are holes through which the terminal itself gets the drop.
    fn update_region(&self, z: &Zone) {
        let s = z.sheet.layer.wl_surface();
        match z.stage {
            Stage::Waiting => self.set_region(s, &z.parts),
            Stage::Offered if z.role == Role::Shelf => self.set_region(s, &[Rect::new(0, 0, z.sheet.rect.w, z.sheet.rect.h)]),
            Stage::Offered => {
                let mut parts = z.parts.clone();
                for b in z.panes().iter().filter_map(|p| draw::buttons(&p.rect)) {
                    parts = crate::geom::subtract(parts, &b.paste);
                }
                self.set_region(s, &parts);
            }
            // The dropped data can only be read while this surface keeps the drag, so it stays a target until then.
            Stage::Working(_) if self.pending.as_ref().is_some_and(|p| p.zone == z.id) => {}
            Stage::Working(_) | Stage::Done(..) => self.set_region(s, &[]),
        }
    }

    fn show_zone(&mut self, i: usize) {
        if !self.zones[i].sheet.configured {
            return;
        }
        self.update_region(&self.zones[i]);
        let z = &self.zones[i];
        let (surface, viewport) = (z.sheet.layer.wl_surface().clone(), z.sheet.viewport.clone());
        let (size, scale) = ((z.sheet.rect.w, z.sheet.rect.h), z.sheet.scale);
        let theme = self.theme.clone();
        let panes = z.panes();
        let whole = Rect::new(0, 0, size.0, size.1);
        match &z.stage {
            Stage::Waiting => self.paint(&surface, &viewport, size, scale, None),
            Stage::Offered => {
                let kind = self.drag.as_ref().map(|d| d.kind.clone()).unwrap_or(Kind::Ignore);
                let shelf = z.role == Role::Shelf;
                let over = z.over;
                let parts = z.parts.clone();
                self.paint(&surface, &viewport, size, scale, Some(&|cx| {
                    if !shelf {
                        // Nothing over the windows in front: they are targets of their own.
                        cx.set_antialias(cairo::Antialias::None);
                        parts.iter().for_each(|p| cx.rectangle(p.x as f64, p.y as f64, p.w as f64, p.h as f64));
                        cx.clip();
                        cx.set_antialias(cairo::Antialias::Default);
                    }
                    for (n, p) in panes.iter().enumerate() {
                        let (title, detail) = match &p.dir {
                            _ if shelf => ("Shelf".to_owned(), "keep as a file".to_owned()),
                            Some(d) => (format!("Save in {}", files::tilde(d)), p.note.clone().unwrap_or_else(|| kind.label())),
                            None => (if p.note.is_some() { "Cannot save here" } else { "Save here" }.to_owned(), p.note.clone().unwrap_or_else(|| kind.label())),
                        };
                        draw::pane(cx, &theme, &PaneView {
                            rect: p.rect,
                            title: &title,
                            detail: &detail,
                            warn: p.note.is_some(),
                            paste: (!shelf).then_some(kind.paste_label()),
                            name: (!shelf && name_button(p).is_some()).then_some("choose a name"),
                            over: over.filter(|o| o.0 == n).map(|o| o.1),
                        });
                    }
                }));
            }
            Stage::Working(text) | Stage::Done(text, _) => {
                let ok = !matches!(z.stage, Stage::Done(_, false));
                let text = text.clone();
                let rect = z.dropped_pane.and_then(|n| panes.get(n)).map_or(whole, |p| p.rect);
                self.paint(&surface, &viewport, size, scale, Some(&|cx| {
                    if !text.is_empty() {
                        draw::toast(cx, &theme, &rect, &text, ok);
                    }
                }));
            }
        }
    }

    fn show_all(&mut self) {
        for i in 0..self.zones.len() {
            self.show_zone(i);
        }
    }

    // ---- dropping -------------------------------------------------------------------------------------------------

    /// The last check for changed windows may be a moment old: is the terminal really what the user sees there?
    fn still_there(&self, i: usize, at: (f64, f64)) -> bool {
        let z = &self.zones[i];
        let Role::Terminal { pid, window, at: laid } = &z.role else { return true };
        let (x, y) = (z.sheet.rect.x + at.0 as i32, z.sheet.rect.y + at.1 as i32);
        let Ok(s) = Screen::read() else { return true };
        // In the scrolling layout, letting go over a column at the edge scrolls it into view: by now the terminal that
        // was under the pointer is next to it.
        let moved = || s.visible(|c| c.address == *window).iter().any(|v| v.client.rect() != *laid);
        s.window_at(x, y).is_some_and(|w| w.pid == *pid) || moved()
    }

    fn dropped(&mut self, i: usize, offer: DragOffer, kind: Kind, at: (f64, f64)) {
        let zone = self.zones[i].id;
        let part = self.zones[i].part_at(at.0, at.1);
        let z = &mut self.zones[i];
        z.dropped_pane = part.map(|p| p.0);
        z.name = if part.is_some_and(|p| p.1 == Part::Name) { Name::Asking(None) } else { Name::Own };
        z.dropped_at = at;
        z.stage = Stage::Working(String::new());
        // Asked for right now: once the pointer moves on to another window, the compositor ignores further requests.
        let ask = |conn: &Connection, offer: &DragOffer, mimes: Vec<String>| {
            let pipes: io::Result<Vec<_>> = mimes.into_iter().map(|m| offer.receive(m.clone()).map(|p| (m, p))).collect();
            let _ = conn.flush();
            pipes
        };
        let pipes = ask(&self.conn, &offer, offer.with_mime_types(|m| kind.wanted(m)));
        let (conn, source, kind2) = (self.conn.clone(), offer.clone(), kind.clone());
        self.pending = Some(Pending { zone, offer, reentered: false });
        self.zones.retain(|z| z.id == zone || matches!(z.stage, Stage::Working(_) | Stage::Done(..)));
        if let Some(i) = self.zone(zone) {
            self.show_zone(i);
        }
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let items = pipes.and_then(|p| offer::read_all(p, offer::STALLED)).and_then(|mut got| {
                if !offer::needs_file_list(&kind2, &got) {
                    return offer::items(&kind2, got);
                }
                // The mail program now writes the attachment to a temporary file. That may take long, and until the
                // drag is ended no click works anywhere, so end it and keep listening: the answer still comes.
                let list = ask(&conn, &source, vec![offer::URI_LIST.to_owned()])?;
                if !list.iter().all(|(_, p)| offer::wait_readable(p, Duration::from_secs(1))) {
                    let _ = tx.send(Msg::EndDrag { zone, name: offer::promised_name(&got) });
                }
                let list = offer::read_all(list, offer::PATIENT)?;
                if list.iter().all(|p| p.data.is_empty()) {
                    return Err(io::Error::other("the other app did not deliver the file"));
                }
                got.extend(list);
                offer::items(&kind2, got)
            });
            let items = items.map(|v| {
                let owns = v.iter().map(files::expected).collect();
                (v, owns)
            });
            let _ = tx.send(Msg::Read { zone, items });
        });
    }

    fn message(&mut self, m: Msg) {
        match m {
            Msg::Panes { zone, panes } => {
                if let Some(i) = self.zone(zone).filter(|_| !panes.is_empty()) {
                    let hovered = self.zones[i].over.is_some();
                    self.zones[i].panes = Some(panes);
                    if matches!(self.zones[i].stage, Stage::Offered) {
                        if hovered && let Ok((x, y)) = hypr::cursor() {
                            let r = self.zones[i].sheet.rect;
                            self.zones[i].over = self.zones[i].part_at((x - r.x) as f64, (y - r.y) as f64);
                        }
                        self.show_zone(i);
                    }
                }
            }
            Msg::EndDrag { zone, name } => {
                self.end_drag(zone);
                if let Some(i) = self.zone(zone) {
                    self.zones[i].stage = Stage::Working("Waiting for the other app...".into());
                    self.show_zone(i);
                    self.ask_name(i, vec![Own { name: name.unwrap_or_default(), is_dir: false }]);
                }
            }
            Msg::Read { zone, items } => {
                self.end_drag(zone);
                let Some(i) = self.zone(zone) else { return };
                match items {
                    Ok((items, owns)) => {
                        self.ask_name(i, owns);
                        self.save(i, items);
                    }
                    Err(e) => self.finished(zone, format!("Nothing saved: {}", files::plain(&e)), false),
                }
            }
            Msg::Saved { zone, kept } => {
                for e in &kept.errors {
                    eprintln!("anydrop: {e}");
                }
                let Some(i) = self.zone(zone) else { return };
                if !kept.saved.is_empty() {
                    match std::mem::take(&mut self.zones[i].name) {
                        Name::Own => {}
                        Name::Chosen(wish) => return self.give_names(zone, kept, wish),
                        Name::Asking(_) => {
                            if let Some((card, _)) = self.naming.as_mut().filter(|(c, _)| c.zone == zone) {
                                card.set_owns(kept.owns.clone());
                                self.zones[i].name = Name::Asking(Some(kept));
                                self.zones[i].stage = Stage::Working(String::new());
                                self.show_zone(i);
                                return self.show_naming();
                            }
                        }
                    }
                }
                let shelf = self.zones[i].role == Role::Shelf;
                self.report(zone, &kept);
                if shelf && !kept.saved.is_empty() {
                    let saved = &kept.saved;
                    let mut paths: Vec<PathBuf> = saved.iter().map(|s| s.path().to_path_buf()).collect();
                    if let Some((card, _)) = &self.card && card.kind == CardKind::Shelf {
                        paths.extend(card.paths().into_iter().filter(|p| !saved.iter().any(|s| s.path() == p)));
                    }
                    let at = hypr::cursor().unwrap_or(self.last_press);
                    self.open_card(Card::new(CardKind::Shelf, None, paths), at);
                }
            }
            Msg::Named { zone, text, ok } => self.finished(zone, text, ok),
            Msg::Paste { zone, text } => {
                if let Some((card, _)) = self.naming.as_mut().filter(|(c, _)| c.zone == zone) {
                    card.paste(&text);
                    self.show_naming();
                }
            }
            Msg::Card { kind, dir, paths, at } => {
                if kind == CardKind::Chip && (self.hold.is_some() || self.card.is_some() || self.naming.is_some()) {
                    return;
                }
                self.open_card(Card::new(kind, dir, paths), at);
            }
        }
    }

    /// Ends the drag of a drop. Even after a failed read: until this is sent the compositor swallows all clicks.
    fn end_drag(&mut self, zone: u64) {
        let Some(p) = self.pending.take_if(|p| p.zone == zone) else { return };
        p.offer.finish();
        p.offer.destroy();
        if p.reentered {
            self.end_stuck_drag();
        }
        let _ = self.conn.flush();
        self.drag = None;
    }

    fn save(&mut self, i: usize, items: Vec<store::Item>) {
        let z = &mut self.zones[i];
        let (zone, at) = (z.id, z.dropped_at);
        let known = z.pane_at(at.0, at.1).and_then(|n| z.panes().get(n).and_then(|p| p.dir.clone()));
        let (pid, size, scale) = match z.role {
            Role::Terminal { pid, .. } => (Some(pid), (z.sheet.rect.w, z.sheet.rect.h), z.sheet.scale),
            Role::Shelf => (None, (0, 0), 1.0),
        };
        let what = files::describe(&items);
        self.show_zone(i);
        self.say_soon(zone, format!("Saving {what}..."));
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let (mut saved, mut errors) = (vec![], vec![]);
            let dir = known.or_else(|| match pid {
                // Dropped before the folder was known.
                Some(pid) => {
                    let panes = term::panes(pid, size, scale);
                    term::nearest(&panes, at.0, at.1).and_then(|i| panes[i].dir.clone())
                }
                None => Some(files::downloads()),
            });
            match dir {
                None => errors.push("the folder of this terminal is unknown".into()),
                Some(dir) => {
                    store::sweep(&dir);
                    for item in &items {
                        // On the shelf, files that already exist stay where they are.
                        if let (None, store::Item::Local(p)) = (pid, item) && !files::vanishes(p) {
                            saved.push(Saved::AlreadyThere(p.clone()));
                            continue;
                        }
                        match store::save(item, &dir) {
                            // Two equal files of the same name in one drop are one here.
                            Ok(s) if saved.iter().any(|o| o.path() == s.path()) => {}
                            Ok(s) => saved.push(s),
                            Err(e) => errors.push(format!("{}: {}", files::item_name(item), files::plain(&e))),
                        }
                    }
                }
            }
            let owns = saved.iter().map(|s| Own::of(s.path())).collect();
            let _ = tx.send(Msg::Saved { zone, kept: Kept { saved, owns, errors } });
        });
    }

    /// For work that is usually done before anyone could read this.
    fn say_soon(&self, zone: u64, text: String) {
        self.after(Duration::from_millis(300), move |app| {
            if let Some(i) = app.zone(zone)
                && matches!(app.zones[i].stage, Stage::Working(_))
                && !matches!(app.zones[i].name, Name::Asking(Some(_)))
            {
                app.zones[i].stage = Stage::Working(text);
                app.show_zone(i);
            }
        });
    }

    fn report(&mut self, zone: u64, kept: &Kept) {
        self.finished(zone, files::summary(&kept.saved, &kept.errors), kept.errors.is_empty());
    }

    fn finished(&mut self, zone: u64, text: String, ok: bool) {
        if self.naming.as_ref().is_some_and(|(c, _)| c.zone == zone) {
            self.naming = None; // there is nothing to name
        }
        let Some(i) = self.zone(zone) else { return };
        self.zones[i].stage = Stage::Done(text, ok);
        self.show_zone(i);
        self.after(Duration::from_millis(if ok { 1800 } else { 6000 }), move |app| {
            app.zones.retain(|z| z.id != zone);
            app.free_memory();
        });
    }

    // ---- choosing a name ------------------------------------------------------------------------------------------

    /// Asks what the files of this drop are to be called, if they were dropped on the button for that. They are saved
    /// under their own names meanwhile, so nothing depends on the answer.
    fn ask_name(&mut self, i: usize, owns: Vec<Own>) {
        let (zone, at) = (self.zones[i].id, self.zones[i].sheet.rect);
        if !matches!(self.zones[i].name, Name::Asking(_)) {
            return;
        }
        if let Some((card, _)) = self.naming.as_mut().filter(|(c, _)| c.zone == zone) {
            card.set_owns(owns);
            return self.show_naming();
        }
        self.end_naming(true);
        let pane = self.zones[i].dropped_pane.and_then(|n| self.zones[i].panes().get(n).cloned());
        let r = pane.as_ref().map_or(Rect::new(0, 0, at.w, at.h), |p| name_button(p).unwrap_or(p.rect)).shift(at.x, at.y);
        let mid = (r.x + r.w / 2, r.y + r.h / 2);
        let sheet = Screen::read().ok().and_then(|screen| {
            let mon = screen.monitor_at(mid.0, mid.1).or(screen.monitors.first())?;
            let area = mon.rect().inset(8);
            let x = (mid.0 - draw::NAME_W / 2).min(area.right() - draw::NAME_W).max(area.x);
            let y = (mid.1 - draw::NAME_FIELD.1 as i32).min(area.bottom() - draw::NAME_H).max(area.y);
            self.open_sheet(mon, Rect::new(x, y, draw::NAME_W, draw::NAME_H), KeyboardInteractivity::Exclusive)
        });
        let Some(sheet) = sheet else {
            self.zones[i].name = Name::Own;
            return;
        };
        sheet.layer.commit();
        let place = pane.and_then(|p| p.dir).map(|d| files::tilde(&d)).unwrap_or_default();
        self.naming = Some((NameCard::new(zone, owns, place), sheet));
    }

    fn show_naming(&mut self) {
        let Some((card, sheet)) = self.naming.as_ref().filter(|(_, s)| s.configured) else { return };
        let (surface, viewport) = (sheet.layer.wl_surface().clone(), sheet.viewport.clone());
        let (card, theme, scale) = (card.clone(), self.theme.clone(), sheet.scale);
        if sheet.leaving {
            self.set_region(&surface, &[]);
            return self.paint(&surface, &viewport, (draw::NAME_W, draw::NAME_H), scale, None);
        }
        self.paint(&surface, &viewport, (draw::NAME_W, draw::NAME_H), scale, Some(&|cx| card.draw(cx, &theme)));
    }

    /// Closes the field. `take` uses what was typed, if anything was; otherwise the files keep their names.
    fn end_naming(&mut self, take: bool) {
        let Some((card, sheet)) = self.naming.take() else { return };
        drop(sheet);
        self.free_memory();
        let Some(i) = self.zone(card.zone) else { return };
        let wish = card.wish().filter(|_| take);
        match (std::mem::take(&mut self.zones[i].name), wish) {
            (Name::Asking(Some(kept)), Some(wish)) => self.give_names(card.zone, kept, wish),
            (Name::Asking(Some(kept)), None) => self.report(card.zone, &kept),
            (_, Some(wish)) => self.zones[i].name = Name::Chosen(wish),
            (_, None) => {}
        }
    }

    fn give_names(&mut self, zone: u64, mut kept: Kept, wish: Wish) {
        self.say_soon(zone, "Saving...".into());
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let failed = store::name_all(&mut kept.saved, wish.names(&kept.owns)).map(|e| files::plain(&e));
            let mut text = files::summary(&kept.saved, &kept.errors);
            if let Some(e) = &failed {
                eprintln!("anydrop: cannot give the chosen name: {e}");
                text = format!("{text}, but not under the new name: {e}");
            }
            let _ = tx.send(Msg::Named { zone, text, ok: failed.is_none() && kept.errors.is_empty() });
        });
    }

    fn name_key(&mut self, e: &KeyEvent) {
        let Some((card, _)) = self.naming.as_mut().filter(|(_, s)| !s.leaving) else { return };
        match card.key(e.keysym, e.utf8.as_deref(), &self.mods) {
            Act::Take => self.end_naming(true),
            Act::Cancel => self.end_naming(false),
            Act::Redraw => self.show_naming(),
            Act::Paste => self.paste_name(),
            Act::Nothing => {}
        }
    }

    fn paste_name(&mut self) {
        let (Some((card, _)), Some(device)) = (&self.naming, &self.device) else { return };
        let Some(offer) = device.data().selection_offer() else { return };
        let Some(Ok(pipe)) = offer.with_mime_types(clip::text_type).map(|m| offer.receive(m)) else { return };
        let _ = self.conn.flush();
        let (zone, tx) = (card.zone, self.tx.clone());
        std::thread::spawn(move || {
            if let Some(text) = clip::read_text(pipe.into()) {
                let _ = tx.send(Msg::Paste { zone, text });
            }
        });
    }

    fn naming_event(&mut self, e: &PointerEvent) {
        let Some((card, _)) = self.naming.as_mut() else { return };
        let (x, y) = e.position;
        match e.kind {
            PointerEventKind::Press { button: BTN_LEFT, .. } if card.on_close(x, y) => return self.end_naming(false),
            PointerEventKind::Press { button: BTN_LEFT, .. } => {
                card.selecting = true;
                card.point(x, false);
            }
            PointerEventKind::Motion { .. } if card.selecting => card.point(x, true),
            PointerEventKind::Release { button: BTN_LEFT, .. } => card.selecting = false,
            _ => return,
        }
        self.show_naming();
    }

    // ---- cards ----------------------------------------------------------------------------------------------------

    fn command(&mut self, mut s: std::os::unix::net::UnixStream) {
        let answer = match ctl::read_command(&mut s) {
            Ok(ctl::Command::Ping) => Ok(()),
            Ok(ctl::Command::Drag(paths)) => hypr::cursor().map(|at| self.open_card(Card::new(CardKind::Files, None, paths), at)),
            Ok(ctl::Command::Pick) => {
                self.pick();
                Ok(())
            }
            Err(e) => Err(e),
        };
        let _ = match answer {
            Ok(()) => s.write_all(b"ok"),
            Err(e) => s.write_all(e.to_string().as_bytes()),
        };
    }

    /// Opens the list of files of the terminal under the pointer, or closes it.
    fn pick(&mut self) {
        self.end_released_drag();
        if self.card.as_ref().is_some_and(|(c, _)| c.kind == CardKind::Files) {
            self.close_card();
        } else {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let Ok(at) = hypr::cursor() else { return };
                let dir = term::dir_at(at).unwrap_or_else(files::downloads);
                let _ = tx.send(Msg::Card { kind: CardKind::Files, paths: files::list(&dir), dir: Some(dir), at });
            });
        }
    }

    /// A drag out of a card that was let go but never confirmed (X11 apps) must not get in the way of a new card.
    fn end_released_drag(&mut self) {
        if self.hold.is_none() {
            self.drag_over(true);
        }
    }

    fn open_card(&mut self, card: Card, at: (i32, i32)) {
        self.end_released_drag();
        if card.kind == CardKind::Files {
            self.end_naming(true); // only one of them can have the keyboard
        }
        self.close_card();
        let Ok(screen) = Screen::read() else { return };
        let Some(mon) = screen.monitor_at(at.0, at.1).or(screen.monitors.first()) else { return };
        self.theme = Theme::load();
        let (w, h) = card.size();
        let area = mon.rect().inset(8);
        // Next to the pointer, so that it never hides the file name just clicked.
        let x = (at.0 + 14).min(area.right() - w).max(area.x);
        let y = if at.1 + 18 + h <= area.bottom() { at.1 + 18 } else { (at.1 - 18 - h).max(area.y) };
        let keyboard = if card.kind == CardKind::Files { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None };
        let Some(sheet) = self.open_sheet(mon, Rect::new(x, y, w, h), keyboard) else { return };
        sheet.layer.commit();
        let chip = card.kind == CardKind::Chip;
        self.card = Some((card, sheet));
        if chip {
            let id = self.id();
            self.card.as_mut().unwrap().0.id = id;
            self.after(Duration::from_secs(4), move |app| app.expire_chip(id));
        }
    }

    fn expire_chip(&mut self, id: u64) {
        let Some((card, _)) = self.card.as_ref().filter(|(c, _)| c.id == id) else { return };
        if card.inside || self.own_drag.is_some() {
            self.after(Duration::from_secs(1), move |app| app.expire_chip(id));
        } else {
            self.close_card();
        }
    }

    fn close_card(&mut self) {
        if self.own_drag.is_none() {
            self.card = None;
            self.free_memory();
        }
    }

    fn show_card(&mut self) {
        let Some((card, sheet)) = &self.card else { return };
        if !sheet.configured {
            return;
        }
        let (surface, viewport) = (sheet.layer.wl_surface().clone(), sheet.viewport.clone());
        let (size, scale) = ((sheet.rect.w, sheet.rect.h), sheet.scale);
        // While its files are being dragged the card must not cover the place they are dragged to.
        if self.own_drag.is_some() || sheet.leaving {
            self.set_region(&surface, &[]);
            return self.paint(&surface, &viewport, size, scale, None);
        }
        self.set_region(&surface, &[Rect::new(0, 0, size.0, size.1)]);
        let (card, theme) = (card.clone(), self.theme.clone());
        self.paint(&surface, &viewport, size, scale, Some(&|cx| card.draw(cx, &theme)));
    }

    fn card_event(&mut self, e: &PointerEvent) {
        let Some((card, _)) = self.card.as_mut() else { return };
        let (x, y) = e.position;
        let mut changed = false;
        match e.kind {
            PointerEventKind::Enter { .. } => {
                card.inside = true;
                changed = card.hover(x, y);
            }
            PointerEventKind::Leave { .. } => {
                card.inside = false;
                changed = card.hover(-1.0, -1.0);
            }
            PointerEventKind::Motion { .. } => match card.press {
                Some(p) if (p.x - x).abs().max((p.y - y).abs()) > 5.0 => return self.start_drag(p),
                Some(_) => {}
                None => changed = card.hover(x, y),
            },
            PointerEventKind::Press { button: BTN_LEFT, serial, .. } => {
                if card.on_close(x, y) {
                    return self.close_card();
                }
                card.press = card.row_at(x, y).map(|row| Press { x, y, serial, row });
            }
            PointerEventKind::Release { button: BTN_LEFT, .. } => {
                if let Some(p) = card.press.take() {
                    changed = card.click(p.row);
                }
            }
            PointerEventKind::Axis { vertical, .. } => {
                let steps = if vertical.discrete != 0 {
                    vertical.discrete * 3
                } else {
                    let sum = card.scrolled + vertical.absolute / 10.0;
                    card.scrolled = sum.fract();
                    sum as i32
                };
                changed = card.scroll_by(steps) | card.hover(x, y);
            }
            _ => {}
        }
        if changed {
            self.show_card();
        }
    }

    fn start_drag(&mut self, p: Press) {
        let (Some((card, sheet)), Some(device)) = (self.card.as_mut(), self.device.as_ref()) else { return };
        card.press = None;
        let paths = card.dragged(p.row);
        if paths.is_empty() {
            return;
        }
        let text = files::count_label(&paths);
        let scale = sheet.scale;
        let origin = sheet.layer.wl_surface().clone();
        let source = self.data_devices.create_drag_and_drop_source(&self.qh, files::DRAG_TYPES.to_vec(), DndAction::Copy);
        let icon = self.compositor.create_surface(&self.qh);
        let viewport = self.viewporter.get_viewport(&icon, &self.qh, ());
        // X11 apps may only read what is dragged while one of them has the keyboard.
        sheet.layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        sheet.layer.commit();
        source.start_drag(device, &origin, Some(&icon), p.serial);
        if icon.version() >= 5 {
            icon.offset(10, 10);
        }
        let theme = self.theme.clone();
        let size = (files::icon_width(&text), 32);
        self.paint(&icon, &viewport, size, scale, Some(&|cx| draw::drag_icon(cx, &theme, size.0 as f64, size.1 as f64, &text)));
        self.own_drag = Some((source, icon, viewport, paths));
        self.show_card();
    }

    fn drag_over(&mut self, delivered: bool) {
        let Some((source, icon, viewport, _)) = self.own_drag.take() else { return };
        viewport.destroy();
        icon.destroy();
        drop(source);
        let keep = self.card.as_ref().is_some_and(|(c, _)| c.kind == CardKind::Shelf || (c.kind == CardKind::Files && !delivered));
        if keep && let Some((c, s)) = &self.card && c.kind == CardKind::Files {
            s.layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        }
        if keep { self.show_card() } else { self.close_card() }
    }

    // ---- file names selected in a terminal ------------------------------------------------------------------------

    /// Called when the primary selection changed and when the button went up, whichever comes second does the work.
    pub fn look_at_selection(&mut self) {
        let recent = self.last_release.is_some_and(|t| t.elapsed() < Duration::from_millis(600));
        if !self.conf.chip || self.hold.is_some() || !recent {
            return;
        }
        let Some(clip) = self.clip.as_mut().filter(|c| c.is_new()) else { return };
        // What is selected in other apps is none of our business, so the text is not even asked for.
        let at = self.last_press;
        if !Screen::read().is_ok_and(|s| s.window_at(at.0, at.1).is_some_and(|w| term::is_terminal(w.pid))) {
            return clip.forget();
        }
        let Some(pipe) = clip.take_new() else { return };
        let _ = self.conn.flush();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let Some(text) = clip::read_text(pipe) else { return };
            let Some(path) = term::dir_at(at).and_then(|dir| files::resolve(&text, &dir)) else { return };
            let at = hypr::cursor().unwrap_or(at);
            let _ = tx.send(Msg::Card { kind: CardKind::Chip, dir: None, paths: vec![path], at });
        });
    }
}

/// The shelf sits in the middle of an outer screen edge: its box and the thin strip that opens it.
fn shelf_place(m: &Monitor, all: &[Monitor]) -> Option<(Rect, Rect)> {
    const W: i32 = 170;
    const H: i32 = 190;
    const EDGE: i32 = 10;
    let r = m.rect();
    let y = r.y + (r.h - H) / 2;
    let free = |x: i32| !all.iter().any(|o| o.id != m.id && o.rect().contains(x as f64, (r.y + r.h / 2) as f64));
    if free(r.right() + 1) {
        Some((Rect::new(r.right() - W, y, W, H), Rect::new(W - EDGE, 0, EDGE, H)))
    } else if free(r.x - 1) {
        Some((Rect::new(r.x, y, W, H), Rect::new(0, 0, EDGE, H)))
    } else {
        None
    }
}

// ---- Wayland events -----------------------------------------------------------------------------------------------

/// Tells the source and the compositor whether a drop here would be taken.
fn accept(offer: &DragOffer, kind: Option<&Kind>) {
    let mime = kind.and_then(|k| offer.with_mime_types(|m| k.wanted(m).into_iter().next()));
    let action = match kind {
        None => DndAction::None,
        Some(_) if offer.source_actions.contains(DndAction::Copy) => DndAction::Copy,
        Some(_) => offer.source_actions,
    };
    offer.accept_mime_type(offer.serial, mime);
    offer.set_actions(action, action);
}

impl DataDeviceHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, x: f64, y: f64, surface: &WlSurface) {
        if let Some(p) = &mut self.pending {
            p.reentered = true;
            return;
        }
        let Some(offer) = self.device.as_ref().and_then(|d| d.data().drag_offer()) else { return };
        let Some(i) = self.zone_of(surface) else { return };
        let kind = offer.with_mime_types(offer::classify);
        if matches!(kind, Kind::Text | Kind::Ignore) || offer.source_actions == DndAction::None {
            // Not for us: get out of the way, the terminal below handles it as always.
            offer.accept_mime_type(offer.serial, None);
            for z in &self.zones {
                self.set_region(z.sheet.layer.wl_surface(), &[]);
                z.sheet.layer.commit();
            }
            return;
        }
        accept(&offer, Some(&kind));
        // Before drawing anything: a release that overtakes the answer counts as refused.
        let _ = self.conn.flush();
        // Hyprland reports the middle of the surface here, not the pointer.
        let r = self.zones[i].sheet.rect;
        let (x, y) = hypr::cursor().map_or((x, y), |(cx, cy)| ((cx - r.x) as f64, (cy - r.y) as f64));
        self.zones[i].over = self.zones[i].part_at(x, y);
        let first = self.drag.is_none();
        self.drag = Some(Drag { kind, zone: Some(self.zones[i].id), at: (x, y) });
        if first {
            for z in self.zones.iter_mut().filter(|z| matches!(z.stage, Stage::Waiting)) {
                z.stage = Stage::Offered;
            }
            self.show_all();
        } else {
            self.show_zone(i);
        }
    }

    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, x: f64, y: f64) {
        let Some(i) = self.drag.as_ref().and_then(|d| d.zone).and_then(|id| self.zone(id)) else { return };
        if let Some(d) = self.drag.as_mut() {
            let z = &self.zones[i];
            let (was, is) = (z.covers(d.at.0, d.at.1), z.covers(x, y));
            d.at = (x, y);
            if was != is && let Some(offer) = self.device.as_ref().and_then(|v| v.data().drag_offer()) {
                accept(&offer, is.then_some(&d.kind));
            }
        }
        let over = self.zones[i].part_at(x, y);
        if over != self.zones[i].over && matches!(self.zones[i].stage, Stage::Offered) {
            self.zones[i].over = over;
            self.show_zone(i);
        }
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        if self.pending.is_some() {
            return;
        }
        let Some(i) = self.drag.as_mut().and_then(|d| d.zone.take()).and_then(|id| self.zone(id)) else { return };
        let z = &mut self.zones[i];
        z.over = hypr::cursor().ok().and_then(|(x, y)| {
            let (x, y) = ((x - z.sheet.rect.x) as f64, (y - z.sheet.rect.y) as f64);
            let n = z.panes().iter().position(|p| draw::buttons(&p.rect).is_some_and(|b| b.paste.contains(x, y)))?;
            Some((n, Part::Paste))
        });
        self.show_zone(i);
    }

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        let Some(offer) = self.device.as_ref().and_then(|d| d.data().drag_offer()) else { return };
        let target = self.zone_of(&offer.surface);
        match (self.drag.as_ref().map(|d| (d.kind.clone(), d.at)), target) {
            (Some((kind, at)), Some(i)) if self.pending.is_none() && self.zones[i].covers(at.0, at.1) && self.still_there(i, at) => {
                self.dropped(i, offer, kind, at)
            }
            _ => {
                accept(&offer, None);
                offer.finish();
                offer.destroy();
            }
        }
    }

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
}

impl DataOfferHandler for App {
    fn source_actions(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
    fn selected_action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
}

impl DataSourceHandler for App {
    fn accept_mime(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: Option<String>) {}
    fn send_request(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, mime: String, mut fd: WritePipe) {
        let Some((.., paths)) = &self.own_drag else { return };
        let data = files::drag_data(&mime, paths);
        std::thread::spawn(move || {
            let _ = fd.write_all(&data);
        });
    }
    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {
        self.drag_over(false);
    }
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {
        self.drag_over(true);
    }
    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        self.zones.retain(|z| z.sheet.layer != *layer);
        if self.card.as_ref().is_some_and(|(_, s)| s.layer == *layer) {
            self.card = None;
        }
        if self.naming.as_ref().is_some_and(|(_, s)| s.layer == *layer) {
            self.end_naming(false);
        }
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, _: LayerSurfaceConfigure, _: u32) {
        if let Some(i) = self.zones.iter().position(|z| z.sheet.layer == *layer) {
            if !std::mem::replace(&mut self.zones[i].sheet.configured, true) {
                self.show_zone(i);
            }
        } else if let Some((_, s)) = self.card.as_mut().filter(|(_, s)| s.layer == *layer)
            && !std::mem::replace(&mut s.configured, true)
        {
            self.show_card();
        } else if let Some((_, s)) = self.naming.as_mut().filter(|(_, s)| s.layer == *layer)
            && !std::mem::replace(&mut s.configured, true)
        {
            self.show_naming();
        }
    }
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for e in events {
            if self.card.as_ref().is_some_and(|(_, s)| s.layer.wl_surface() == &e.surface) {
                self.card_event(e);
            } else if self.naming.as_ref().is_some_and(|(_, s)| s.layer.wl_surface() == &e.surface) {
                self.naming_event(e);
            } else if self.zone_of(&e.surface).is_some() && !matches!(e.kind, PointerEventKind::Leave { .. }) && self.pending.is_none() {
                // Ordinary pointer events never reach a zone during a drag, so the release was missed: clear the way.
                self.hold = None;
                self.drop_idle_zones();
            }
        }
    }
}

impl KeyboardHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &WlSurface, _: u32) {}
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, e: KeyEvent) {
        if self.naming.is_some() {
            return self.name_key(&e);
        }
        let Some((card, _)) = self.card.as_mut() else { return };
        match e.keysym {
            Keysym::Escape if card.filter.is_empty() => self.close_card(),
            Keysym::Escape => {
                card.set_filter(String::new());
                self.show_card();
            }
            Keysym::BackSpace => {
                card.backspace();
                self.show_card();
            }
            _ => {
                if let Some(t) = e.utf8.filter(|t| !t.chars().any(char::is_control)) {
                    let f = format!("{}{t}", card.filter);
                    card.set_filter(f);
                    self.show_card();
                }
            }
        }
    }
    fn repeat_key(&mut self, c: &Connection, q: &QueueHandle<Self>, k: &wl_keyboard::WlKeyboard, s: u32, e: KeyEvent) {
        self.press_key(c, q, k, s, e);
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, m: Modifiers, _: RawModifiers, _: u32) {
        self.mods = m;
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.use_seat(&seat);
    }
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            // A held key repeats, as in any other text field.
            let again = Box::new(|app: &mut App, k: &wl_keyboard::WlKeyboard, e: KeyEvent| {
                let (conn, qh) = (app.conn.clone(), app.qh.clone());
                app.press_key(&conn, &qh, k, 0, e);
            });
            self.keyboard = self.seat_state.get_keyboard_with_repeat(qh, &seat, None, self.lh.clone(), again).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer && let Some(p) = self.pointer.take() {
            p.release();
        }
        if cap == Capability::Keyboard && let Some(k) = self.keyboard.take() {
            k.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        // Hyprland lists a monitor before we can put anything on it: look again, during a drag that is due at once.
        if let Some(l) = &mut self.layout {
            l.clear();
        }
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &wl_output::WlOutput) {}
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_seat!(App);
delegate_pointer!(App);
delegate_keyboard!(App);
delegate_layer!(App);
delegate_data_device!(App);
delegate_registry!(App);
delegate_noop!(App: WpViewporter);
delegate_noop!(App: WpViewport);
