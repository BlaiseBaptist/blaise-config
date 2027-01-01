//! The Wayland filter. Discord only ever talks to this, never to sway.
//!
//! It offers a short allowlist of protocols and makes every window look
//! permanently focused: sway's focus changes are absorbed here, and whatever
//! they would have carried (modifiers, clipboard, which of its windows) waits for the next real
//! key press or click, which gives the focus away by itself.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use wl_proxy::fixed::Fixed;
use wl_proxy::global_mapper::GlobalMapper;
use wl_proxy::object::{Object, ObjectCoreApi, ObjectRcUtils};
use wl_proxy::protocols::ObjectInterface;
use wl_proxy::protocols::wayland::wl_compositor::{WlCompositor, WlCompositorHandler};
use wl_proxy::protocols::wayland::wl_data_device::{WlDataDevice, WlDataDeviceHandler};
use wl_proxy::protocols::wayland::wl_data_device_manager::{
    WlDataDeviceManager, WlDataDeviceManagerDndAction, WlDataDeviceManagerHandler,
};
use wl_proxy::protocols::wayland::wl_data_offer::{WlDataOffer, WlDataOfferHandler};
use wl_proxy::protocols::wayland::wl_display::{WlDisplay, WlDisplayHandler};
use wl_proxy::protocols::wayland::wl_keyboard::{
    WlKeyboard, WlKeyboardHandler, WlKeyboardKeyState, WlKeyboardKeymapFormat,
};
use wl_proxy::protocols::wayland::wl_output::WlOutput;
use wl_proxy::protocols::wayland::wl_pointer::{WlPointer, WlPointerButtonState, WlPointerHandler};
use wl_proxy::protocols::wayland::wl_registry::{WlRegistry, WlRegistryHandler};
use wl_proxy::protocols::wayland::wl_seat::{WlSeat, WlSeatHandler};
use wl_proxy::protocols::wayland::wl_surface::{WlSurface, WlSurfaceHandler};
use wl_proxy::protocols::wayland::wl_touch::{WlTouch, WlTouchHandler};
use wl_proxy::protocols::xdg_decoration_unstable_v1::zxdg_decoration_manager_v1::{
    ZxdgDecorationManagerV1, ZxdgDecorationManagerV1Handler,
};
use wl_proxy::protocols::xdg_decoration_unstable_v1::zxdg_toplevel_decoration_v1::{
    ZxdgToplevelDecorationV1, ZxdgToplevelDecorationV1Handler, ZxdgToplevelDecorationV1Mode,
};
use wl_proxy::protocols::xdg_shell::xdg_surface::{XdgSurface, XdgSurfaceHandler};
use wl_proxy::protocols::xdg_shell::xdg_toplevel::{XdgToplevel, XdgToplevelHandler};
use wl_proxy::protocols::xdg_shell::xdg_wm_base::{XdgWmBase, XdgWmBaseHandler};

/// Everything else is hidden. Notable absences: foreign-toplevel (lists every
/// window and which one is focused), idle-notify, screencopy, data-control,
/// primary selection, xdg-activation, virtual input, presentation-time.
fn allowed(interface: ObjectInterface) -> bool {
    use ObjectInterface::*;
    matches!(
        interface,
        WlCompositor
            | WlSubcompositor
            | WlShm
            | WlSeat
            | WlOutput
            | WlDataDeviceManager
            | XdgWmBase
            | ZxdgDecorationManagerV1
            | ZxdgOutputManagerV1
            | ZwpLinuxDmabufV1
            | WpLinuxDrmSyncobjManagerV1
            | WpViewporter
            | WpFractionalScaleManagerV1
            | WpCursorShapeManagerV1
            | WpSinglePixelBufferManagerV1
    )
}

const STATE_ACTIVATED: u32 = 4;
const STATE_SUSPENDED: u32 = 9;
/// Super opens sway's shortcuts, so it usually precedes a focus change.
const KEY_SUPER: [u32; 2] = [125, 126];
const MOD_SUPER: u32 = 1 << 6;

type Shared<T> = Rc<RefCell<T>>;
type Conn = Shared<Connection>;

/// State of one client connection.
#[derive(Default)]
struct Connection {
    /// Surfaces of configured windows, oldest first.
    windows: Vec<Rc<WlSurface>>,
    keyboards: Vec<Shared<Keyboard>>,
    clipboards: Vec<Shared<Clipboard>>,
    /// Keyed by the toplevel's unique id.
    toplevels: HashMap<u64, Shared<Window>>,
    /// The last serial the client was shown. It may not learn of later ones, as
    /// they would reveal that something was hidden from it.
    serial: u32,
}

impl Connection {
    /// Real input is about to reach the client, so nothing is left to hide.
    fn reveal(&mut self) {
        for kb in &self.keyboards {
            kb.borrow_mut().reveal();
        }
        for cb in &self.clipboards {
            cb.borrow_mut().reveal();
        }
    }

    /// Gives keyboards without a focused surface the newest window.
    fn adopt(&mut self) {
        let Some(window) = self.windows.last() else {
            return;
        };
        for kb in &self.keyboards {
            kb.borrow_mut().adopt(self.serial, window);
        }
    }

    fn forget_surface(&mut self, surface: &Rc<WlSurface>, surface_alive: bool) {
        self.windows.retain(|w| !Rc::ptr_eq(w, surface));
        for kb in &self.keyboards {
            kb.borrow_mut().forget(self.serial, surface, surface_alive);
        }
        self.adopt();
    }
}

fn now_ms() -> u32 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is valid for writes.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    (ts.tv_sec as u64 * 1000 + ts.tv_nsec as u64 / 1_000_000) as u32
}

pub struct Display;

impl WlDisplayHandler for Display {
    fn handle_get_registry(&mut self, slf: &Rc<WlDisplay>, registry: &Rc<WlRegistry>) {
        slf.send_get_registry(registry);
        registry.set_handler(Registry::default());
    }
}

thread_local! {
    /// The proxy runs each connection on a thread of its own, and a client may
    /// make several registries, which must share their state.
    static CONN: Conn = Conn::default();
}

#[derive(Default)]
struct Registry {
    filter: GlobalMapper,
}

impl WlRegistryHandler for Registry {
    fn handle_global(
        &mut self,
        slf: &Rc<WlRegistry>,
        name: u32,
        interface: ObjectInterface,
        version: u32,
    ) {
        if allowed(interface) {
            self.filter.forward_global(slf, name, interface, version);
        } else {
            self.filter.ignore_global(name);
        }
    }

    fn handle_global_remove(&mut self, slf: &Rc<WlRegistry>, name: u32) {
        self.filter.forward_global_remove(slf, name);
    }

    fn handle_bind(&mut self, slf: &Rc<WlRegistry>, name: u32, id: Rc<dyn Object>) {
        self.filter.forward_bind(slf, name, &id);
        let conn = CONN.with(Rc::clone);
        if let Some(o) = id.try_downcast::<WlCompositor>() {
            o.set_handler(CompositorHandler(conn));
        } else if let Some(o) = id.try_downcast::<WlSeat>() {
            o.set_handler(SeatHandler(conn));
        } else if let Some(o) = id.try_downcast::<WlDataDeviceManager>() {
            o.set_handler(ClipboardManagerHandler(conn));
        } else if let Some(o) = id.try_downcast::<XdgWmBase>() {
            o.set_handler(WmBaseHandler(conn));
        } else if let Some(o) = id.try_downcast::<ZxdgDecorationManagerV1>() {
            o.set_handler(DecorationManagerHandler(conn));
        }
    }
}

// ---------------------------------------------------------------- surfaces

struct CompositorHandler(Conn);

impl WlCompositorHandler for CompositorHandler {
    fn handle_create_surface(&mut self, slf: &Rc<WlCompositor>, id: &Rc<WlSurface>) {
        slf.send_create_surface(id);
        id.set_handler(SurfaceHandler {
            conn: self.0.clone(),
            outputs: Vec::new(),
        });
    }
}

struct SurfaceHandler {
    conn: Conn,
    /// Outputs the client believes it is on; `true` once sway said otherwise.
    outputs: Vec<(Rc<WlOutput>, bool)>,
}

impl WlSurfaceHandler for SurfaceHandler {
    fn handle_destroy(&mut self, slf: &Rc<WlSurface>) {
        self.conn.borrow_mut().forget_surface(slf, false);
        slf.send_destroy();
    }

    /// A hidden workspace makes windows leave their output. Only pass a leave
    /// on once the window is on some other output.
    fn handle_leave(&mut self, slf: &Rc<WlSurface>, output: &Rc<WlOutput>) {
        for (o, left) in &mut self.outputs {
            if Rc::ptr_eq(o, output) {
                *left = true;
            }
        }
        self.flush_leaves(slf);
    }

    fn handle_enter(&mut self, slf: &Rc<WlSurface>, output: &Rc<WlOutput>) {
        match self.outputs.iter_mut().find(|(o, _)| Rc::ptr_eq(o, output)) {
            Some((_, left)) => *left = false,
            None => {
                self.outputs.push((output.clone(), false));
                slf.send_enter(output);
            }
        }
        self.flush_leaves(slf);
    }
}

impl SurfaceHandler {
    fn flush_leaves(&mut self, slf: &Rc<WlSurface>) {
        if self.outputs.iter().any(|(_, left)| !left) {
            self.outputs.retain(|(o, left)| {
                if *left {
                    slf.send_leave(o);
                }
                !left
            });
        }
    }
}

// ----------------------------------------------------------------- windows

#[derive(Clone, PartialEq)]
struct Configure {
    width: i32,
    height: i32,
    states: Vec<u32>,
}

/// What the client has been told about one toplevel.
#[derive(Default)]
struct Window {
    last: Option<Configure>,
    pending: Option<Configure>,
    /// The next configure must reach the client even if it looks unchanged.
    must_send: bool,
}

struct WmBaseHandler(Conn);

impl XdgWmBaseHandler for WmBaseHandler {
    fn handle_get_xdg_surface(
        &mut self,
        slf: &Rc<XdgWmBase>,
        id: &Rc<XdgSurface>,
        surface: &Rc<WlSurface>,
    ) {
        slf.send_get_xdg_surface(id, surface);
        id.set_handler(XdgSurfaceState {
            conn: self.0.clone(),
            surface: surface.clone(),
            toplevel: None,
            unacked: Vec::new(),
            deferred_ack: None,
        });
    }
}

struct XdgSurfaceState {
    conn: Conn,
    surface: Rc<WlSurface>,
    toplevel: Option<(Rc<XdgToplevel>, Shared<Window>)>,
    /// Serials the client has seen but not acknowledged yet.
    unacked: Vec<u32>,
    /// A swallowed serial. Acknowledging it before an older one that the
    /// client still holds would be a protocol error.
    deferred_ack: Option<u32>,
}

impl XdgSurfaceHandler for XdgSurfaceState {
    fn handle_get_toplevel(&mut self, slf: &Rc<XdgSurface>, id: &Rc<XdgToplevel>) {
        slf.send_get_toplevel(id);
        let window = Shared::<Window>::default();
        self.conn
            .borrow_mut()
            .toplevels
            .insert(id.unique_id(), window.clone());
        self.toplevel = Some((id.clone(), window.clone()));
        id.set_handler(ToplevelHandler {
            conn: self.conn.clone(),
            surface: self.surface.clone(),
            window,
        });
    }

    fn handle_set_window_geometry(
        &mut self,
        slf: &Rc<XdgSurface>,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) {
        if let Some((_, window)) = &self.toplevel {
            let mut w = window.borrow_mut();
            // The client resized itself, so a repeated size is news to it.
            let resized = w
                .last
                .as_ref()
                .is_some_and(|l| (l.width, l.height) != (width, height));
            w.must_send |= resized;
        }
        slf.send_set_window_geometry(x, y, width, height);
    }

    fn handle_configure(&mut self, slf: &Rc<XdgSurface>, serial: u32) {
        if let Some((toplevel, window)) = &self.toplevel {
            let mut w = window.borrow_mut();
            if let Some(new) = w.pending.take() {
                if !w.must_send && w.last.as_ref() == Some(&new) {
                    if self.unacked.is_empty() {
                        slf.send_ack_configure(serial);
                    } else {
                        self.deferred_ack = Some(serial);
                    }
                    return;
                }
                let states: Vec<u8> = new.states.iter().flat_map(|s| s.to_ne_bytes()).collect();
                toplevel.send_configure(new.width, new.height, &states);
                w.last = Some(new);
            }
            w.must_send = false;
        }
        self.conn.borrow_mut().serial = serial;
        self.deferred_ack = None;
        self.unacked.push(serial);
        slf.send_configure(serial);
    }

    fn handle_ack_configure(&mut self, slf: &Rc<XdgSurface>, serial: u32) {
        slf.send_ack_configure(serial);
        if let Some(i) = self.unacked.iter().position(|s| *s == serial) {
            self.unacked.drain(..=i);
        }
        if self.unacked.is_empty()
            && let Some(serial) = self.deferred_ack.take()
        {
            slf.send_ack_configure(serial);
        }
        if self.toplevel.is_some() {
            let mut conn = self.conn.borrow_mut();
            if !conn.windows.iter().any(|w| Rc::ptr_eq(w, &self.surface)) {
                conn.windows.push(self.surface.clone());
                conn.adopt();
            }
        }
    }
}

struct ToplevelHandler {
    conn: Conn,
    surface: Rc<WlSurface>,
    window: Shared<Window>,
}

impl XdgToplevelHandler for ToplevelHandler {
    fn handle_configure(&mut self, _slf: &Rc<XdgToplevel>, width: i32, height: i32, states: &[u8]) {
        let mut states: Vec<u32> = states
            .chunks_exact(4)
            .map(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]))
            .filter(|s| *s != STATE_ACTIVATED && *s != STATE_SUSPENDED)
            .collect();
        states.push(STATE_ACTIVATED);
        states.sort_unstable();
        self.window.borrow_mut().pending = Some(Configure {
            width,
            height,
            states,
        });
    }

    fn handle_configure_bounds(&mut self, slf: &Rc<XdgToplevel>, width: i32, height: i32) {
        self.window.borrow_mut().must_send = true;
        slf.send_configure_bounds(width, height);
    }

    fn handle_wm_capabilities(&mut self, slf: &Rc<XdgToplevel>, capabilities: &[u8]) {
        self.window.borrow_mut().must_send = true;
        slf.send_wm_capabilities(capabilities);
    }

    // These are promised a configure in reply, changed or not.
    fn handle_set_maximized(&mut self, slf: &Rc<XdgToplevel>) {
        self.window.borrow_mut().must_send = true;
        slf.send_set_maximized();
    }

    fn handle_unset_maximized(&mut self, slf: &Rc<XdgToplevel>) {
        self.window.borrow_mut().must_send = true;
        slf.send_unset_maximized();
    }

    fn handle_set_fullscreen(&mut self, slf: &Rc<XdgToplevel>, output: Option<&Rc<WlOutput>>) {
        self.window.borrow_mut().must_send = true;
        slf.send_set_fullscreen(output);
    }

    fn handle_unset_fullscreen(&mut self, slf: &Rc<XdgToplevel>) {
        self.window.borrow_mut().must_send = true;
        slf.send_unset_fullscreen();
    }

    fn handle_destroy(&mut self, slf: &Rc<XdgToplevel>) {
        let mut conn = self.conn.borrow_mut();
        conn.toplevels.remove(&slf.unique_id());
        conn.forget_surface(&self.surface, true);
        slf.send_destroy();
    }
}

struct DecorationManagerHandler(Conn);

impl ZxdgDecorationManagerV1Handler for DecorationManagerHandler {
    fn handle_get_toplevel_decoration(
        &mut self,
        slf: &Rc<ZxdgDecorationManagerV1>,
        id: &Rc<ZxdgToplevelDecorationV1>,
        toplevel: &Rc<XdgToplevel>,
    ) {
        slf.send_get_toplevel_decoration(id, toplevel);
        if let Some(window) = self.0.borrow().toplevels.get(&toplevel.unique_id()) {
            id.set_handler(DecorationHandler {
                window: window.clone(),
                last: None,
            });
        }
    }
}

struct DecorationHandler {
    window: Shared<Window>,
    last: Option<ZxdgToplevelDecorationV1Mode>,
}

impl ZxdgToplevelDecorationV1Handler for DecorationHandler {
    fn handle_set_mode(
        &mut self,
        slf: &Rc<ZxdgToplevelDecorationV1>,
        mode: ZxdgToplevelDecorationV1Mode,
    ) {
        self.last = None;
        slf.send_set_mode(mode);
    }

    fn handle_unset_mode(&mut self, slf: &Rc<ZxdgToplevelDecorationV1>) {
        self.last = None;
        slf.send_unset_mode();
    }

    fn handle_configure(
        &mut self,
        slf: &Rc<ZxdgToplevelDecorationV1>,
        mode: ZxdgToplevelDecorationV1Mode,
    ) {
        if self.last != Some(mode) {
            self.last = Some(mode);
            self.window.borrow_mut().must_send = true;
            slf.send_configure(mode);
        }
    }
}

// ------------------------------------------------------------------- input

struct SeatHandler(Conn);

impl WlSeatHandler for SeatHandler {
    fn handle_get_keyboard(&mut self, slf: &Rc<WlSeat>, id: &Rc<WlKeyboard>) {
        slf.send_get_keyboard(id);
        let keyboard = Rc::new(RefCell::new(Keyboard {
            obj: id.clone(),
            ready: false,
            focus: None,
            live: false,
            keys: Vec::new(),
            mods: Mods::default(),
            pending_mods: None,
            pending_focus: None,
        }));
        self.0.borrow_mut().keyboards.push(keyboard.clone());
        id.set_handler(KeyboardHandler {
            conn: self.0.clone(),
            keyboard,
        });
    }

    fn handle_get_pointer(&mut self, slf: &Rc<WlSeat>, id: &Rc<WlPointer>) {
        slf.send_get_pointer(id);
        id.set_handler(PointerHandler(self.0.clone()));
    }

    fn handle_get_touch(&mut self, slf: &Rc<WlSeat>, id: &Rc<WlTouch>) {
        slf.send_get_touch(id);
        id.set_handler(TouchHandler(self.0.clone()));
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Mods {
    depressed: u32,
    latched: u32,
    locked: u32,
    group: u32,
}

struct Keyboard {
    obj: Rc<WlKeyboard>,
    /// The keymap has been sent, so an enter may follow.
    ready: bool,
    /// The surface the client believes has the keyboard.
    focus: Option<Rc<WlSurface>>,
    /// The client has had real input since sway last moved the focus.
    live: bool,
    keys: Vec<u32>,
    mods: Mods,
    pending_mods: Option<(u32, Mods)>,
    /// Another of Discord's windows that sway has since moved the focus to.
    pending_focus: Option<(u32, Rc<WlSurface>)>,
}

impl Keyboard {
    fn reveal(&mut self) {
        self.live = true;
        if let Some((serial, surface)) = self.pending_focus.take() {
            self.release_all(serial);
            if let Some(old) = self.focus.take() {
                self.obj.send_leave(serial, &old);
            }
            self.enter(serial, &surface);
        }
        if let Some((serial, mods)) = self.pending_mods.take() {
            self.set_mods(serial, mods);
        }
    }

    fn set_mods(&mut self, serial: u32, mods: Mods) {
        if self.mods != mods {
            self.mods = mods;
            self.send_mods(serial);
        }
    }

    fn send_mods(&self, serial: u32) {
        let m = self.mods;
        self.obj
            .send_modifiers(serial, m.depressed, m.latched, m.locked, m.group);
    }

    /// Lets go of everything held, so that no key repeats or sticks.
    fn release_all(&mut self, serial: u32) {
        for key in std::mem::take(&mut self.keys) {
            self.obj
                .send_key(serial, now_ms(), key, WlKeyboardKeyState::RELEASED);
        }
        let mods = Mods {
            depressed: 0,
            latched: 0,
            ..self.mods
        };
        self.set_mods(serial, mods);
    }

    fn enter(&mut self, serial: u32, surface: &Rc<WlSurface>) {
        self.focus = Some(surface.clone());
        self.obj.send_enter(serial, surface, &[]);
        self.send_mods(serial);
    }

    fn adopt(&mut self, serial: u32, surface: &Rc<WlSurface>) {
        if self.ready && self.focus.is_none() {
            self.enter(serial, surface);
        }
    }

    fn forget(&mut self, serial: u32, surface: &Rc<WlSurface>, surface_alive: bool) {
        self.pending_focus.take_if(|(_, s)| Rc::ptr_eq(s, surface));
        if self.focus.as_ref().is_some_and(|f| Rc::ptr_eq(f, surface)) {
            self.release_all(serial);
            if surface_alive {
                self.obj.send_leave(serial, surface);
            }
            self.focus = None;
        }
    }
}

struct KeyboardHandler {
    conn: Conn,
    keyboard: Shared<Keyboard>,
}

impl WlKeyboardHandler for KeyboardHandler {
    fn handle_keymap(
        &mut self,
        slf: &Rc<WlKeyboard>,
        format: WlKeyboardKeymapFormat,
        fd: &Rc<std::os::fd::OwnedFd>,
        size: u32,
    ) {
        slf.send_keymap(format, fd, size);
        self.keyboard.borrow_mut().ready = true;
        self.conn.borrow_mut().adopt();
    }

    fn handle_enter(
        &mut self,
        _slf: &Rc<WlKeyboard>,
        serial: u32,
        surface: &Rc<WlSurface>,
        _keys: &[u8],
    ) {
        let mut kb = self.keyboard.borrow_mut();
        kb.live = false;
        let shown = kb.focus.as_ref().is_some_and(|f| Rc::ptr_eq(f, surface));
        kb.pending_focus = (!shown).then(|| (serial, surface.clone()));
    }

    fn handle_leave(&mut self, _slf: &Rc<WlKeyboard>, serial: u32, _surface: &Rc<WlSurface>) {
        let mut kb = self.keyboard.borrow_mut();
        kb.live = false;
        kb.pending_mods = None;
        kb.pending_focus = None;
        kb.release_all(serial);
    }

    fn handle_key(
        &mut self,
        slf: &Rc<WlKeyboard>,
        serial: u32,
        time: u32,
        key: u32,
        state: WlKeyboardKeyState,
    ) {
        if KEY_SUPER.contains(&key) {
            return;
        }
        if state == WlKeyboardKeyState::PRESSED {
            self.conn.borrow_mut().reveal();
            self.keyboard.borrow_mut().keys.push(key);
        } else {
            let mut kb = self.keyboard.borrow_mut();
            let Some(i) = kb.keys.iter().position(|k| *k == key) else {
                // Pressed before Discord got the focus.
                return;
            };
            if state == WlKeyboardKeyState::RELEASED {
                kb.keys.swap_remove(i);
            }
        }
        slf.send_key(serial, time, key, state);
    }

    fn handle_modifiers(
        &mut self,
        _slf: &Rc<WlKeyboard>,
        serial: u32,
        depressed: u32,
        latched: u32,
        locked: u32,
        group: u32,
    ) {
        let mods = Mods {
            depressed: depressed & !MOD_SUPER,
            latched: latched & !MOD_SUPER,
            locked,
            group,
        };
        let mut kb = self.keyboard.borrow_mut();
        if kb.live {
            kb.set_mods(serial, mods);
        } else {
            kb.pending_mods = Some((serial, mods));
        }
    }

    fn handle_release(&mut self, slf: &Rc<WlKeyboard>) {
        let keyboard = &self.keyboard;
        self.conn
            .borrow_mut()
            .keyboards
            .retain(|k| !Rc::ptr_eq(k, keyboard));
        slf.send_release();
    }
}

struct PointerHandler(Conn);

impl WlPointerHandler for PointerHandler {
    fn handle_button(
        &mut self,
        slf: &Rc<WlPointer>,
        serial: u32,
        time: u32,
        button: u32,
        state: WlPointerButtonState,
    ) {
        self.0.borrow_mut().reveal();
        slf.send_button(serial, time, button, state);
    }
}

struct TouchHandler(Conn);

impl WlTouchHandler for TouchHandler {
    fn handle_down(
        &mut self,
        slf: &Rc<WlTouch>,
        serial: u32,
        time: u32,
        surface: &Rc<WlSurface>,
        id: i32,
        x: Fixed,
        y: Fixed,
    ) {
        self.0.borrow_mut().reveal();
        slf.send_down(serial, time, surface, id, x, y);
    }
}

// --------------------------------------------------------------- clipboard

/// Sway hands over the clipboard with the keyboard focus, so each offer is
/// held back until the client gets real input.
struct Clipboard {
    obj: Rc<WlDataDevice>,
    /// Offers announced by sway that the client hasn't been told of.
    held: Vec<(Rc<WlDataOffer>, Shared<Offer>)>,
    pending: Option<Option<Rc<WlDataOffer>>>,
}

impl Clipboard {
    fn announce(&mut self, offer: &Rc<WlDataOffer>) {
        if let Some(i) = self.held.iter().position(|(o, _)| Rc::ptr_eq(o, offer)) {
            let (_, contents) = self.held.swap_remove(i);
            offer.unset_handler();
            self.obj.send_data_offer(offer);
            let contents = contents.borrow();
            for mime in &contents.mimes {
                offer.send_offer(mime);
            }
            if let Some(actions) = contents.source_actions {
                offer.send_source_actions(actions);
            }
        }
    }

    fn reveal(&mut self) {
        if let Some(selection) = self.pending.take() {
            if let Some(offer) = &selection {
                self.announce(offer);
            }
            self.obj.send_selection(selection.as_ref());
        }
    }
}

struct ClipboardManagerHandler(Conn);

impl WlDataDeviceManagerHandler for ClipboardManagerHandler {
    fn handle_get_data_device(
        &mut self,
        slf: &Rc<WlDataDeviceManager>,
        id: &Rc<WlDataDevice>,
        seat: &Rc<WlSeat>,
    ) {
        slf.send_get_data_device(id, seat);
        let clipboard = Rc::new(RefCell::new(Clipboard {
            obj: id.clone(),
            held: Vec::new(),
            pending: None,
        }));
        self.0.borrow_mut().clipboards.push(clipboard.clone());
        id.set_handler(ClipboardHandler {
            conn: self.0.clone(),
            clipboard,
        });
    }
}

struct ClipboardHandler {
    conn: Conn,
    clipboard: Shared<Clipboard>,
}

impl WlDataDeviceHandler for ClipboardHandler {
    fn handle_data_offer(&mut self, _slf: &Rc<WlDataDevice>, id: &Rc<WlDataOffer>) {
        let contents = Shared::<Offer>::default();
        id.set_handler(HeldOffer(contents.clone()));
        self.clipboard
            .borrow_mut()
            .held
            .push((id.clone(), contents));
    }

    fn handle_selection(&mut self, _slf: &Rc<WlDataDevice>, id: Option<&Rc<WlDataOffer>>) {
        let mut cb = self.clipboard.borrow_mut();
        if let Some(Some(old)) = cb.pending.replace(id.cloned())
            && let Some(i) = cb.held.iter().position(|(o, _)| Rc::ptr_eq(o, &old))
        {
            cb.held.swap_remove(i);
            old.send_destroy();
        }
    }

    /// Something is being dragged over the window, which shows by itself.
    fn handle_enter(
        &mut self,
        slf: &Rc<WlDataDevice>,
        serial: u32,
        surface: &Rc<WlSurface>,
        x: Fixed,
        y: Fixed,
        id: Option<&Rc<WlDataOffer>>,
    ) {
        if let Some(offer) = id {
            self.clipboard.borrow_mut().announce(offer);
        }
        slf.send_enter(serial, surface, x, y, id);
    }

    fn handle_release(&mut self, slf: &Rc<WlDataDevice>) {
        let clipboard = &self.clipboard;
        self.conn
            .borrow_mut()
            .clipboards
            .retain(|c| !Rc::ptr_eq(c, clipboard));
        slf.send_release();
    }
}

#[derive(Default)]
struct Offer {
    mimes: Vec<String>,
    source_actions: Option<WlDataDeviceManagerDndAction>,
}

/// Collects what sway says about an offer until it is announced.
struct HeldOffer(Shared<Offer>);

impl WlDataOfferHandler for HeldOffer {
    fn handle_offer(&mut self, _slf: &Rc<WlDataOffer>, mime_type: &str) {
        self.0.borrow_mut().mimes.push(mime_type.to_owned());
    }

    fn handle_source_actions(
        &mut self,
        _slf: &Rc<WlDataOffer>,
        source_actions: WlDataDeviceManagerDndAction,
    ) {
        self.0.borrow_mut().source_actions = Some(source_actions);
    }
}
