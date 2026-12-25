//! Watches the primary selection (text selected with the mouse) through ext-data-control, without needing focus.

use crate::app::App;
use std::fs::File;
use std::io::Read;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::sync::Mutex;
use std::time::Duration;
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop, event_created_child};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self as device, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self as offer, ExtDataControlOfferV1},
};

const MAX: u64 = 4096;

pub struct Watch {
    manager: ExtDataControlManagerV1,
    device: Option<ExtDataControlDeviceV1>,
    primary: Option<ExtDataControlOfferV1>,
    /// Set when the selection changed and nobody looked at it yet.
    fresh: bool,
    /// The compositor reports the current selection once at the start; that one is old news.
    started: bool,
}

impl Watch {
    pub fn bind(globals: &GlobalList, qh: &QueueHandle<App>) -> Option<Watch> {
        let manager = globals.bind(qh, 1..=1, ()).ok()?;
        Some(Watch { manager, device: None, primary: None, fresh: false, started: false })
    }

    pub fn watch(&mut self, seat: &WlSeat, qh: &QueueHandle<App>) {
        self.device = Some(self.manager.get_data_device(seat, qh, ()));
    }

    pub fn is_new(&self) -> bool {
        self.fresh
    }

    pub fn forget(&mut self) {
        self.fresh = false;
    }

    /// Asks for the text of a selection made since the last call.
    pub fn take_new(&mut self) -> Option<OwnedFd> {
        if !std::mem::take(&mut self.fresh) {
            return None;
        }
        let o = self.primary.as_ref()?;
        let mimes = o.data::<Mutex<Vec<String>>>()?.lock().ok()?.clone();
        let mime = text_type(&mimes)?;
        let mut fds = [0; 2];
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
            return None;
        }
        // SAFETY: both descriptors were just created and are owned by nobody else.
        let (r, w) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        o.receive(mime, w.as_fd());
        Some(r)
    }
}

/// The best way to ask for text, if there is any.
pub fn text_type(offered: &[String]) -> Option<String> {
    let known = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
    known.into_iter().find(|w| offered.iter().any(|m| m == w)).map(str::to_owned)
}

pub fn read_text(fd: OwnedFd) -> Option<String> {
    if !crate::offer::wait_readable(&fd, Duration::from_millis(500)) {
        return None;
    }
    let mut data = Vec::new();
    File::from(fd).take(MAX + 1).read_to_end(&mut data).ok()?;
    (data.len() as u64 <= MAX).then(|| String::from_utf8(data).ok()).flatten()
}

impl Dispatch<ExtDataControlDeviceV1, ()> for App {
    fn event(app: &mut App, _: &ExtDataControlDeviceV1, e: device::Event, _: &(), _: &Connection, _: &QueueHandle<App>) {
        let Some(c) = app.clip.as_mut() else { return };
        match e {
            device::Event::Selection { id: Some(o) } => o.destroy(),
            device::Event::PrimarySelection { id } => {
                if let Some(old) = std::mem::replace(&mut c.primary, id) {
                    old.destroy();
                }
                let started = std::mem::replace(&mut c.started, true);
                c.fresh = started && c.primary.is_some();
                app.look_at_selection();
            }
            device::Event::Finished => c.device = None,
            _ => {}
        }
    }
    event_created_child!(App, ExtDataControlDeviceV1, [
        device::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, Mutex::new(Vec::new())),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, Mutex<Vec<String>>> for App {
    fn event(_: &mut App, _: &ExtDataControlOfferV1, e: offer::Event, mimes: &Mutex<Vec<String>>, _: &Connection, _: &QueueHandle<App>) {
        if let (offer::Event::Offer { mime_type }, Ok(mut m)) = (e, mimes.lock()) {
            m.push(mime_type);
        }
    }
}

delegate_noop!(App: ExtDataControlManagerV1);
