use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Read};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use satuk::bindings::{Action, Chord};
use satuk::config::Config;
use satuk::desktop::Desktop;
use satuk::diagnostic::Diagnostic;
use satuk::effect::{App, ConfigOutcome, Effect};
use satuk::event::{Event, Request};
use satuk::geometry::{Rect, Size};
use satuk::ipc::{self, IpcError, Server};
use satuk::output::OutputId;
use satuk::window::{Flags, Kind, WindowId, WindowSpec};
use serde_json::json;
use signal_hook::SigId;
use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::low_level::pipe as signal_pipe;
use x11rb::connection::Connection;
use x11rb::cookie::Cookie;
use x11rb::errors::ConnectionError;
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::xproto::{
    Atom, ButtonIndex, CLIENT_MESSAGE_EVENT, CONFIGURE_NOTIFY_EVENT, ChangeWindowAttributesAux,
    Circulate, ClientMessageData, ClientMessageEvent, ConfigWindow, ConfigureNotifyEvent,
    ConfigureRequestEvent, ConfigureWindowAux, CreateWindowAux, EventMask, GrabMode, InputFocus,
    KeyPressEvent, MapState, Mapping, ModMask, Window, WindowClass, change_window_attributes,
    configure_window, create_window, destroy_window, get_property, get_selection_owner,
    get_window_attributes, grab_button, kill_client, map_window, query_tree, send_event,
    set_input_focus, set_selection_owner, ungrab_button, unmap_window,
};
use x11rb::rust_connection::RustConnection;

use crate::atoms::Atoms;
use crate::clients::{Client, Unmanaged};
use crate::ewmh;
use crate::hints;
use crate::info::Trace;
use crate::keys::Keys;
use crate::locale::Catalog;
use crate::outputs;
use crate::struts;

const EVENT_SLICE: usize = 256;
const IPC_TICK: rustix::event::Timespec = rustix::event::Timespec {
    tv_sec: 0,
    tv_nsec: 200_000_000,
};

pub struct Options {
    pub config: Option<PathBuf>,
}

pub struct Failure {
    pub code: i32,
    pub message: String,
}

struct Cache {
    client_list: Vec<u64>,
    stacking: Vec<u64>,
    desktops: u32,
    current: u32,
    work_area: Rect,
    names: Vec<String>,
    active: u64,
    desktop_index: BTreeMap<WindowId, u32>,
}

impl Cache {
    fn empty() -> Cache {
        Cache {
            client_list: Vec::new(),
            stacking: Vec::new(),
            desktops: 0,
            current: 0,
            work_area: Rect::default(),
            names: Vec::new(),
            active: 0,
            desktop_index: BTreeMap::new(),
        }
    }
}

pub struct Manager {
    conn: RustConnection,
    root: Window,
    display: String,
    atoms: Atoms,
    desktop: Desktop,
    ipc: Option<Server>,
    clients: BTreeMap<WindowId, Client>,
    unmanaged: BTreeMap<WindowId, Unmanaged>,
    order: Vec<WindowId>,
    stacking: Vec<WindowId>,
    keys: Keys,
    catalog: Catalog,
    trace: Trace,
    check: Window,
    signal_read: UnixStream,
    signal_ids: Vec<SigId>,
    children: Vec<Child>,
    output_state: BTreeMap<OutputId, Rect>,
    cache: Cache,
    last_timestamp: u32,
    randr: bool,
    screen_size: (i32, i32),
    stopping: bool,
    exit_code: i32,
}

pub fn run() -> i32 {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let catalog = Catalog::system();
    let trace = Trace::new();
    if arguments
        .iter()
        .any(|argument| argument == "--help" || argument == "-h")
    {
        println!("{}", catalog.text("usage.line"));
        println!("{}", catalog.text("usage.detail"));
        return 0;
    }
    let options = match parse_args(&arguments, &catalog) {
        Ok(options) => options,
        Err(failure) => return report_failure(&trace, failure),
    };
    match Manager::start(&catalog, &trace, options) {
        Ok(manager) => manager.loop_until_exit(),
        Err(failure) => report_failure(&trace, failure),
    }
}

fn report_failure(trace: &Trace, failure: Failure) -> i32 {
    eprintln!("{}", failure.message);
    trace.emit(
        "error",
        json!({ "code": failure.code, "message": failure.message }),
    );
    failure.code
}

fn parse_args(arguments: &[String], catalog: &Catalog) -> Result<Options, Failure> {
    let mut options = Options { config: None };
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--config" => {
                let Some(value) = arguments.get(index + 1) else {
                    return Err(Failure {
                        code: 2,
                        message: catalog.format("arg.missing", &[("option", "--config")]),
                    });
                };
                options.config = Some(PathBuf::from(value));
                index += 2;
            }
            other => {
                return Err(Failure {
                    code: 2,
                    message: catalog.format("arg.unknown", &[("argument", other)]),
                });
            }
        }
    }
    Ok(options)
}

fn reply<Reply: x11rb::x11_utils::TryParse>(
    cookie: Cookie<'_, RustConnection, Reply>,
) -> Result<Option<Reply>, ConnectionError> {
    match cookie.reply() {
        Ok(value) => Ok(Some(value)),
        Err(_) => Ok(None),
    }
}

fn valid_desktop_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 200
        && id.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_')
        })
}

fn config_path(options: &Options) -> Option<PathBuf> {
    if let Some(path) = &options.config {
        return Some(path.clone());
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("satuk-desktop").join("desktop.toml"))
}

fn ipc_socket_path() -> Option<PathBuf> {
    match std::env::var("SATUK_SOCKET") {
        Ok(value) if !value.is_empty() => Some(PathBuf::from(value)),
        _ => ipc::socket_path(|name| std::env::var(name).ok()),
    }
}

fn bind_ipc(trace: &Trace, catalog: &Catalog) -> Option<Server> {
    let path = ipc_socket_path()?;
    match Server::bind(&path) {
        Ok(server) => {
            trace.emit(
                "ipc",
                json!({ "socket": path.display().to_string(), "status": "bound" }),
            );
            Some(server)
        }
        Err(error) => {
            let key = if matches!(error, IpcError::Busy(_)) {
                "ipc.busy"
            } else {
                "ipc.failed"
            };
            let note = catalog.format(
                key,
                &[
                    ("path", &path.display().to_string()),
                    ("error", &error.to_string()),
                ],
            );
            trace.message("ipc", &note);
            trace.emit(
                "ipc",
                json!({ "socket": path.display().to_string(), "status": "unavailable" }),
            );
            None
        }
    }
}

fn load_config(path: Option<&Path>, catalog: &Catalog) -> (Config, Option<String>) {
    let Some(path) = path else {
        return (Config::default(), None);
    };
    let shown = path.display().to_string();
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) => {
            let note = catalog.format("config.missing", &[("path", &shown)]);
            return (Config::default(), Some(note));
        }
    };
    match Config::parse(&text) {
        Ok(config) => (config, None),
        Err(diagnostics) => {
            let rendered = diagnostics
                .iter()
                .map(|diagnostic: &Diagnostic| diagnostic.render(catalog.core(), "desktop.toml"))
                .collect::<Vec<_>>()
                .join(" ");
            let note = catalog.format(
                "config.failed",
                &[("path", &shown), ("diagnostic", &rendered)],
            );
            (Config::default(), Some(note))
        }
    }
}

impl Manager {
    fn start(catalog: &Catalog, trace: &Trace, options: Options) -> Result<Manager, Failure> {
        let display = std::env::var("DISPLAY").unwrap_or_default();
        if display.is_empty() {
            return Err(Failure {
                code: 1,
                message: catalog.text("display.missing"),
            });
        }
        let connect_error = |error: String| Failure {
            code: 1,
            message: catalog.format(
                "connect.failed",
                &[("display", &display), ("error", &error)],
            ),
        };
        let (conn, screen) =
            RustConnection::connect(None).map_err(|error| connect_error(error.to_string()))?;
        let roots = &conn.setup().roots;
        let Some(screen_info) = roots.get(screen) else {
            return Err(connect_error(format!("screen {screen}")));
        };
        let root = screen_info.root;
        let screen_size = (
            i32::from(screen_info.width_in_pixels),
            i32::from(screen_info.height_in_pixels),
        );
        let atoms =
            Atoms::intern(&conn, screen).map_err(|error| connect_error(error.to_string()))?;
        let owner = get_selection_owner(&conn, atoms.wm_s)
            .ok()
            .and_then(|cookie| cookie.reply().ok());
        if owner.is_some_and(|found| found.owner != 0) {
            return Err(Failure {
                code: 3,
                message: catalog.format("wm.busy", &[("display", &display)]),
            });
        }
        let randr = outputs::init(&conn, root);
        let mut keys = Keys::new();
        keys.refresh(&conn);
        let (config, note) = load_config(config_path(&options).as_deref(), catalog);
        let outputs = outputs::enumerate(&conn, root, screen_size);
        let (desktop, effects) = Desktop::new(config, outputs);
        let check = conn
            .generate_id()
            .map_err(|error| connect_error(error.to_string()))?;
        if create_window(
            &conn,
            0,
            check,
            root,
            -1,
            -1,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new().override_redirect(1),
        )
        .is_err()
        {
            return Err(connect_error("check window".to_string()));
        }
        ewmh::install_check_window_properties(&conn, &atoms, root, check);
        if set_selection_owner(&conn, check, atoms.wm_s, 0u32).is_err() {
            return Err(Failure {
                code: 3,
                message: catalog.format("wm.busy", &[("display", &display)]),
            });
        }
        let root_mask = ChangeWindowAttributesAux::new().event_mask(
            EventMask::SUBSTRUCTURE_REDIRECT
                | EventMask::SUBSTRUCTURE_NOTIFY
                | EventMask::BUTTON_PRESS
                | EventMask::FOCUS_CHANGE
                | EventMask::PROPERTY_CHANGE
                | EventMask::ENTER_WINDOW
                | EventMask::KEY_PRESS
                | EventMask::KEY_RELEASE,
        );
        if change_window_attributes(&conn, root, &root_mask).is_err() {
            return Err(connect_error("root event mask".to_string()));
        }
        let (signal_read, signal_write) = UnixStream::pair().map_err(|error| Failure {
            code: 1,
            message: error.to_string(),
        })?;
        let mut signal_ids = Vec::new();
        let first_write = signal_write.try_clone().map_err(|error| Failure {
            code: 1,
            message: error.to_string(),
        })?;
        for (signal, target) in [(SIGTERM, first_write), (SIGINT, signal_write)] {
            match signal_pipe::register(signal, target) {
                Ok(id) => signal_ids.push(id),
                Err(error) => {
                    return Err(Failure {
                        code: 1,
                        message: error.to_string(),
                    });
                }
            }
        }
        let _ = signal_read.set_nonblocking(true);
        let ipc = bind_ipc(trace, catalog);
        let mut manager = Manager {
            conn,
            root,
            display,
            atoms,
            desktop,
            ipc,
            clients: BTreeMap::new(),
            unmanaged: BTreeMap::new(),
            order: Vec::new(),
            stacking: Vec::new(),
            keys,
            catalog: catalog.clone(),
            trace: trace.clone(),
            check,
            signal_read,
            signal_ids,
            children: Vec::new(),
            output_state: BTreeMap::new(),
            cache: Cache::empty(),
            last_timestamp: 0,
            randr,
            screen_size,
            stopping: false,
            exit_code: 0,
        };
        for output in manager.desktop.outputs() {
            manager.output_state.insert(output.id, output.logical);
        }
        for effect in effects {
            manager.execute(effect);
        }
        let bindings: Vec<(Chord, Action)> = manager.desktop.config().bindings.iter().collect();
        manager
            .keys
            .grab_chords(&manager.conn, manager.root, &bindings);
        manager.adopt_children();
        manager.refresh_reserved();
        manager.refresh_ewmh(true);
        if let Some(note) = note {
            manager.trace.message("config", &note);
        }
        manager.trace.emit(
            "startup",
            json!({
                "display": manager.display,
                "screen": screen,
                "randr": manager.randr,
                "outputs": manager.desktop.outputs().len(),
                "clients": manager.clients.len(),
                "socket": manager.ipc.as_ref().map(|server| server.socket().display().to_string()),
                "version": crate::info::version(),
            }),
        );
        Ok(manager)
    }

    fn loop_until_exit(mut self) -> i32 {
        let mut pending: VecDeque<XEvent> = VecDeque::new();
        let code = 'main: loop {
            if self.stopping {
                break 'main self.exit_code;
            }
            if self.conn.flush().is_err() {
                break 'main 1;
            }
            let drained = match self.conn.poll_for_event() {
                Ok(Some(event)) => {
                    pending.push_back(event);
                    true
                }
                Ok(None) => false,
                Err(_) => break 'main 1,
            };
            self.service_ipc();
            if !drained && pending.is_empty() {
                if self.wait_readable().is_err() {
                    break 'main 1;
                }
                self.drain_signals();
                continue;
            }
            for _ in 0..EVENT_SLICE {
                let Some(event) = pending.pop_front() else {
                    break;
                };
                if self.handle(event, &mut pending).is_err() {
                    break 'main 1;
                }
            }
            self.reap();
        };
        self.shutdown();
        code
    }

    fn wait_readable(&self) -> io::Result<()> {
        use rustix::event::{PollFd, PollFlags, poll};
        let mut fds = vec![
            PollFd::new(self.conn.stream(), PollFlags::IN),
            PollFd::new(&self.signal_read, PollFlags::IN),
        ];
        if let Some(server) = self.ipc.as_ref() {
            fds.push(PollFd::new(server, PollFlags::IN));
        }
        let timeout = if self.ipc.is_some() {
            Some(IPC_TICK)
        } else {
            None
        };
        match poll(&mut fds, timeout.as_ref()) {
            Ok(_) => Ok(()),
            Err(rustix::io::Errno::INTR) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    fn service_ipc(&mut self) {
        let Some(server) = self.ipc.as_mut() else {
            return;
        };
        let mut events = Vec::new();
        let effects = server.poll(&mut self.desktop, &mut events);
        if effects.is_empty() {
            return;
        }
        for effect in &effects {
            self.execute(effect.clone());
        }
        self.refresh_ewmh(false);
        if let Some(server) = self.ipc.as_mut() {
            server.broadcast(&effects);
        }
    }

    fn drain_signals(&mut self) {
        let mut buffer = [0u8; 64];
        loop {
            match self.signal_read.read(&mut buffer) {
                Ok(0) => break,
                Ok(_) => {
                    self.stopping = true;
                    self.exit_code = 0;
                }
                Err(ref error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    }

    fn reap(&mut self) {
        self.children
            .retain_mut(|child| !matches!(child.try_wait(), Ok(Some(_))));
    }

    fn note_time(&mut self, time: u32) {
        if time != 0 {
            self.last_timestamp = time;
        }
    }

    fn handle(
        &mut self,
        event: XEvent,
        pending: &mut VecDeque<XEvent>,
    ) -> Result<(), ConnectionError> {
        match event {
            XEvent::KeyPress(press) => {
                self.note_time(press.time);
                self.on_key_press(&press);
            }
            XEvent::KeyRelease(release) => {
                self.note_time(release.time);
                self.on_key_release(release.detail, pending);
            }
            XEvent::ButtonPress(press) => {
                self.note_time(press.time);
                self.on_button_press(press.event);
            }
            XEvent::EnterNotify(enter) => {
                self.note_time(enter.time);
                self.on_enter(enter.event);
            }
            XEvent::MapRequest(request) => self.on_map_request(request.window)?,
            XEvent::ConfigureRequest(request) => self.on_configure_request(request),
            XEvent::UnmapNotify(unmap) => self.on_unmap(unmap.window),
            XEvent::DestroyNotify(destroy) => self.on_destroy(destroy.window),
            XEvent::ClientMessage(message) => self.on_client_message(message),
            XEvent::PropertyNotify(property) => {
                self.note_time(property.time);
                self.on_property(property.window, property.atom)?;
            }
            XEvent::MappingNotify(mapping) => self.on_mapping(mapping.request),
            XEvent::RandrNotify(_) | XEvent::RandrScreenChangeNotify(_) => self.refresh_outputs(),
            XEvent::SelectionClear(_) => {
                self.stopping = true;
                self.exit_code = 3;
            }
            XEvent::Error(error) => {
                self.trace.emit(
                    "xerror",
                    json!({ "code": error.error_code, "sequence": error.sequence }),
                );
            }
            _ => {}
        }
        Ok(())
    }

    fn on_key_press(&mut self, press: &KeyPressEvent) {
        if !self.keys.press(press.detail) {
            return;
        }
        if let Some(chord) = self.keys.chord(press.state.into(), press.detail) {
            self.apply(Event::Key(chord));
        }
    }

    fn on_key_release(&mut self, keycode: u8, pending: &mut VecDeque<XEvent>) {
        match self.conn.poll_for_event() {
            Ok(Some(XEvent::KeyPress(follow))) if follow.detail == keycode => {
                self.note_time(follow.time);
            }
            Ok(Some(other)) => pending.push_front(other),
            Ok(None) => {}
            Err(_) => {}
        }
        self.keys.release(keycode);
    }

    fn on_button_press(&mut self, window: Window) {
        let id = WindowId(u64::from(window));
        if self.clients.contains_key(&id) {
            let _ = x11rb::protocol::xproto::circulate_window(
                &self.conn,
                Circulate::LOWER_HIGHEST,
                window,
            );
            self.raise_to_top(id);
            self.apply(Event::WindowRequest {
                window: id,
                request: Request::Activate,
            });
        }
    }

    fn on_enter(&mut self, window: Window) {
        if !self.desktop.config().focus.follow_pointer {
            return;
        }
        let id = WindowId(u64::from(window));
        if self.clients.contains_key(&id) {
            self.apply(Event::WindowRequest {
                window: id,
                request: Request::Activate,
            });
        }
    }

    fn on_map_request(&mut self, window: Window) -> Result<(), ConnectionError> {
        let id = WindowId(u64::from(window));
        if self.clients.contains_key(&id) || self.unmanaged.contains_key(&id) {
            return Ok(());
        }
        let attributes = reply(get_window_attributes(&self.conn, window)?)?;
        let Some(attributes) = attributes else {
            return Ok(());
        };
        if attributes.override_redirect {
            return Ok(());
        }
        let types = hints::read_window_type(&self.conn, window, self.atoms.net_wm_window_type)
            .unwrap_or_default();
        if self.unmanaged_type(&types) {
            self.adopt_unmanaged(window);
            let _ = map_window(&self.conn, window);
            self.refresh_reserved();
            return Ok(());
        }
        self.manage(window);
        Ok(())
    }

    fn unmanaged_type(&self, types: &[Atom]) -> bool {
        let Some(first) = types.first() else {
            return false;
        };
        *first == self.atoms.net_wm_window_type_dock
            || *first == self.atoms.net_wm_window_type_desktop
            || *first == self.atoms.net_wm_window_type_menu
            || *first == self.atoms.net_wm_window_type_popup_menu
            || *first == self.atoms.net_wm_window_type_tooltip
            || *first == self.atoms.net_wm_window_type_combo
            || *first == self.atoms.net_wm_window_type_dnd
            || *first == self.atoms.net_wm_window_type_notification
    }

    fn kind_from_types(&self, types: &[Atom]) -> Kind {
        let Some(first) = types.first() else {
            return Kind::Normal;
        };
        if *first == self.atoms.net_wm_window_type_dialog {
            Kind::Dialog
        } else if *first == self.atoms.net_wm_window_type_utility {
            Kind::Utility
        } else if *first == self.atoms.net_wm_window_type_toolbar {
            Kind::Toolbar
        } else if *first == self.atoms.net_wm_window_type_splash {
            Kind::Splash
        } else {
            Kind::Normal
        }
    }

    fn manage(&mut self, window: Window) {
        let atoms = self.atoms;
        let id = WindowId(u64::from(window));
        let (instance, class) = hints::read_class(&self.conn, window, atoms.wm_class);
        let title = hints::read_title(&self.conn, window, atoms.net_wm_name, atoms.wm_name)
            .unwrap_or_default();
        let types = hints::read_window_type(&self.conn, window, atoms.net_wm_window_type)
            .unwrap_or_default();
        let kind = self.kind_from_types(&types);
        let transient = hints::read_transient_for(&self.conn, window, atoms.wm_transient_for)
            .map(|parent| WindowId(u64::from(parent)));
        let minimum = hints::read_size_hints(&self.conn, window, atoms.wm_normal_hints)
            .map(|found| found.minimum)
            .unwrap_or((0, 0));
        let wm_hints = hints::read_wm_hints(&self.conn, window, atoms.wm_hints);
        let protocols = hints::read_protocols(&self.conn, window, atoms.wm_protocols);
        let state_atoms =
            hints::cardinals(&self.conn, window, atoms.net_wm_state).unwrap_or_default();
        let flags = Flags {
            fullscreen: state_atoms.contains(&atoms.net_wm_state_fullscreen),
            maximized: state_atoms.contains(&atoms.net_wm_state_maximized_vert)
                || state_atoms.contains(&atoms.net_wm_state_maximized_horz),
            sticky: state_atoms.contains(&atoms.net_wm_state_sticky),
            ..Flags::default()
        };
        ewmh::install_client_properties(&self.conn, &atoms, window);
        let mask = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        let _ = change_window_attributes(&self.conn, window, &mask);
        let _ = grab_button(
            &self.conn,
            true,
            window,
            EventMask::BUTTON_PRESS,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
            0u32,
            0u32,
            ButtonIndex::ANY,
            ModMask::ANY,
        );
        let client = Client {
            id,
            window,
            rect: Rect::default(),
            unmap_count: 0,
            input_hint: wm_hints.and_then(|found| found.input),
            take_focus: protocols.contains(&atoms.wm_take_focus),
            delete_window: protocols.contains(&atoms.wm_delete_window),
            kind,
        };
        self.clients.insert(id, client);
        self.order.push(id);
        self.stacking.push(id);
        let spec = WindowSpec {
            id,
            app: class,
            instance,
            title,
            kind,
            transient,
            min: Size::new(minimum.0, minimum.1),
            floating: None,
            tiled: None,
            flags,
        };
        self.apply(Event::WindowAdded(spec));
    }

    fn adopt_unmanaged(&mut self, window: Window) {
        let atoms = self.atoms;
        let id = WindowId(u64::from(window));
        let strut = hints::cardinals(&self.conn, window, atoms.net_wm_strut_partial)
            .and_then(|values| struts::parse(&values))
            .or_else(|| {
                hints::cardinals(&self.conn, window, atoms.net_wm_strut)
                    .and_then(|values| struts::parse(&values))
            });
        let mask = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        let _ = change_window_attributes(&self.conn, window, &mask);
        self.unmanaged.insert(id, Unmanaged { id, window, strut });
    }

    fn release_to_unmanaged(&mut self, id: WindowId, window: Window) {
        if self.clients.remove(&id).is_none() {
            return;
        }
        self.order.retain(|found| *found != id);
        self.stacking.retain(|found| *found != id);
        let _ = ungrab_button(&self.conn, ButtonIndex::ANY, window, ModMask::ANY);
        let atoms = self.atoms;
        for property in [
            atoms.wm_state,
            atoms.net_frame_extents,
            atoms.net_wm_allowed_actions,
            atoms.net_wm_desktop,
        ] {
            ewmh::delete(&self.conn, window, property);
        }
        self.trace.emit(
            "adopt",
            json!({ "window": id.0, "dock": true, "status": "released" }),
        );
        self.apply(Event::WindowRemoved(id));
        self.adopt_unmanaged(window);
        self.refresh_reserved();
    }

    fn promote_to_managed(&mut self, id: WindowId, window: Window) {
        if self.unmanaged.remove(&id).is_none() {
            return;
        }
        self.refresh_reserved();
        self.trace.emit(
            "adopt",
            json!({ "window": id.0, "dock": false, "status": "managed" }),
        );
        self.manage(window);
    }

    fn on_window_type_change(&mut self, window: Window, id: WindowId) {
        let atoms = self.atoms;
        if self.clients.contains_key(&id) {
            let types = hints::read_window_type(&self.conn, window, atoms.net_wm_window_type)
                .unwrap_or_default();
            if self.unmanaged_type(&types) {
                self.release_to_unmanaged(id, window);
            }
            return;
        }
        if self.unmanaged.contains_key(&id) {
            let types = hints::read_window_type(&self.conn, window, atoms.net_wm_window_type)
                .unwrap_or_default();
            if !self.unmanaged_type(&types) {
                self.promote_to_managed(id, window);
            }
        }
    }

    fn on_configure_request(&mut self, request: ConfigureRequestEvent) {
        let window = request.window;
        let id = WindowId(u64::from(window));
        if self.clients.contains_key(&id) {
            let types = hints::read_window_type(&self.conn, window, self.atoms.net_wm_window_type)
                .unwrap_or_default();
            if self.unmanaged_type(&types) {
                self.release_to_unmanaged(id, window);
            }
        }
        let managed = self.clients.contains_key(&id);
        let floating = self
            .desktop
            .window(id)
            .is_some_and(|found| found.floating.is_some());
        let visible = self.desktop.is_window_visible(id);
        if !managed {
            let mut aux = ConfigureWindowAux::new();
            if request.value_mask.contains(ConfigWindow::X) {
                aux = aux.x(i32::from(request.x));
            }
            if request.value_mask.contains(ConfigWindow::Y) {
                aux = aux.y(i32::from(request.y));
            }
            if request.value_mask.contains(ConfigWindow::WIDTH) {
                aux = aux.width(u32::from(request.width));
            }
            if request.value_mask.contains(ConfigWindow::HEIGHT) {
                aux = aux.height(u32::from(request.height));
            }
            let _ = configure_window(&self.conn, window, &aux);
            return;
        }
        if !floating || !visible {
            let current = self
                .clients
                .get(&id)
                .map(|client| client.rect)
                .unwrap_or_default();
            let _ = configure_window(
                &self.conn,
                window,
                &ConfigureWindowAux::new()
                    .x(current.x)
                    .y(current.y)
                    .width(current.w.max(0) as u32)
                    .height(current.h.max(0) as u32),
            );
            if let Some(current) = self.desktop.window(id).and_then(|found| found.configured) {
                self.send_synthetic_configure(window, current);
            }
            return;
        }
        let Some(client) = self.clients.get(&id) else {
            return;
        };
        let mut rect = client.rect;
        if request.value_mask.contains(ConfigWindow::X) {
            rect.x = i32::from(request.x);
        }
        if request.value_mask.contains(ConfigWindow::Y) {
            rect.y = i32::from(request.y);
        }
        if request.value_mask.contains(ConfigWindow::WIDTH) {
            rect.w = i32::from(request.width);
        }
        if request.value_mask.contains(ConfigWindow::HEIGHT) {
            rect.h = i32::from(request.height);
        }
        let minimum = self
            .desktop
            .window(id)
            .map(|found| found.min)
            .unwrap_or_default();
        let owner = self
            .desktop
            .window(id)
            .and_then(|found| found.output)
            .unwrap_or(OutputId(0));
        let area = self
            .desktop
            .output(owner)
            .map(|found| found.work_area())
            .unwrap_or(Rect::new(0, 0, self.screen_size.0, self.screen_size.1));
        rect = rect
            .with_size(rect.size().at_least(minimum))
            .fit_inside(area);
        let _ = configure_window(
            &self.conn,
            window,
            &ConfigureWindowAux::new()
                .x(rect.x)
                .y(rect.y)
                .width(rect.w.max(0) as u32)
                .height(rect.h.max(0) as u32),
        );
        if let Some(client) = self.clients.get_mut(&id) {
            client.rect = rect;
        }
        self.send_synthetic_configure(window, rect);
        self.apply(Event::WindowFloating { window: id, rect });
    }

    fn on_unmap(&mut self, window: Window) {
        let id = WindowId(u64::from(window));
        let counted = self.clients.get_mut(&id).is_some_and(|client| {
            if client.unmap_count > 0 {
                client.unmap_count -= 1;
                true
            } else {
                false
            }
        });
        if counted {
            return;
        }
        if self.clients.remove(&id).is_some() {
            let atoms = self.atoms;
            ewmh::set_wm_state_property(&self.conn, &atoms, window, ewmh::WITHDRAWN_STATE);
            ewmh::delete(&self.conn, window, atoms.net_wm_state);
            self.order.retain(|found| *found != id);
            self.stacking.retain(|found| *found != id);
            self.apply(Event::WindowRemoved(id));
        } else if self.unmanaged.remove(&id).is_some() {
            self.refresh_reserved();
        }
    }

    fn on_destroy(&mut self, window: Window) {
        let id = WindowId(u64::from(window));
        if self.clients.remove(&id).is_some() {
            self.order.retain(|found| *found != id);
            self.stacking.retain(|found| *found != id);
            self.apply(Event::WindowRemoved(id));
        } else if self.unmanaged.remove(&id).is_some() {
            self.refresh_reserved();
        }
    }

    fn on_client_message(&mut self, message: ClientMessageEvent) {
        let atoms = self.atoms;
        let window = message.window;
        let id = WindowId(u64::from(window));
        let data = message.data.as_data32();
        if message.type_ == atoms.wm_change_state && self.clients.contains_key(&id) {
            let request = if data[0] == ewmh::ICONIC_STATE {
                Some(Request::Minimize)
            } else if data[0] == ewmh::NORMAL_STATE {
                Some(Request::Restore)
            } else {
                None
            };
            if let Some(request) = request {
                self.apply(Event::WindowRequest {
                    window: id,
                    request,
                });
            }
            return;
        }
        if message.type_ == atoms.net_active_window && self.clients.contains_key(&id) {
            self.apply(Event::WindowRequest {
                window: id,
                request: Request::Activate,
            });
            return;
        }
        if message.type_ == atoms.net_close_window && self.clients.contains_key(&id) {
            self.apply(Event::WindowRequest {
                window: id,
                request: Request::Close,
            });
            return;
        }
        if message.type_ == atoms.net_wm_state && self.clients.contains_key(&id) {
            let action = data[0];
            for property in [data[1], data[2]] {
                if property == 0 {
                    continue;
                }
                let Some(request) = self.state_request(id, action, property) else {
                    continue;
                };
                self.apply(Event::WindowRequest {
                    window: id,
                    request,
                });
            }
        }
    }

    fn state_request(&self, id: WindowId, action: u32, property: u32) -> Option<Request> {
        let atoms = self.atoms;
        let flags = self.desktop.window(id)?.flags;
        let fullscreen = property == atoms.net_wm_state_fullscreen;
        let maximize = property == atoms.net_wm_state_maximized_vert
            || property == atoms.net_wm_state_maximized_horz;
        if !fullscreen && !maximize {
            return None;
        }
        const REMOVE: u32 = 0;
        const ADD: u32 = 1;
        const TOGGLE: u32 = 2;
        let target = if action == ADD {
            true
        } else if action == REMOVE {
            false
        } else if action == TOGGLE {
            if fullscreen {
                !flags.fullscreen
            } else {
                !flags.maximized
            }
        } else {
            return None;
        };
        Some(if fullscreen {
            Request::Fullscreen(target)
        } else {
            Request::Maximize(target)
        })
    }

    fn on_property(&mut self, window: Window, atom: Atom) -> Result<(), ConnectionError> {
        let atoms = self.atoms;
        let id = WindowId(u64::from(window));
        if atom == atoms.net_wm_strut_partial || atom == atoms.net_wm_strut {
            if let Some(found) = self.unmanaged.get_mut(&id) {
                let values = hints::cardinals(&self.conn, window, atom).unwrap_or_default();
                found.strut = struts::parse(&values);
                self.refresh_reserved();
            }
            return Ok(());
        }
        if atom == atoms.net_wm_window_type {
            self.on_window_type_change(window, id);
            return Ok(());
        }
        if !self.clients.contains_key(&id) {
            return Ok(());
        }
        if atom == atoms.net_wm_name || atom == atoms.wm_name {
            let title = hints::read_title(&self.conn, window, atoms.net_wm_name, atoms.wm_name)
                .unwrap_or_default();
            self.apply(Event::WindowTitle { window: id, title });
        } else if atom == atoms.wm_normal_hints {
            let minimum = hints::read_size_hints(&self.conn, window, atoms.wm_normal_hints)
                .map(|found| found.minimum)
                .unwrap_or((0, 0));
            self.apply(Event::WindowMinSize {
                window: id,
                min: Size::new(minimum.0, minimum.1),
            });
        } else if atom == atoms.wm_hints
            && let Some(found) = hints::read_wm_hints(&self.conn, window, atoms.wm_hints)
            && found.urgent
        {
            self.apply(Event::WindowUrgent { window: id });
        } else if atom == atoms.net_wm_state {
            self.sync_state_property(window, id);
        }
        Ok(())
    }

    fn sync_state_property(&mut self, window: Window, id: WindowId) {
        let atoms = self.atoms;
        let desired = hints::cardinals(&self.conn, window, atoms.net_wm_state).unwrap_or_default();
        let Some(flags) = self.desktop.window(id).map(|found| found.flags) else {
            return;
        };
        let wanted_fullscreen = desired.contains(&atoms.net_wm_state_fullscreen);
        if wanted_fullscreen != flags.fullscreen {
            self.apply(Event::WindowRequest {
                window: id,
                request: Request::Fullscreen(wanted_fullscreen),
            });
        }
        let Some(flags) = self.desktop.window(id).map(|found| found.flags) else {
            return;
        };
        let wanted_max = desired.contains(&atoms.net_wm_state_maximized_vert)
            || desired.contains(&atoms.net_wm_state_maximized_horz);
        if wanted_max != flags.maximized {
            self.apply(Event::WindowRequest {
                window: id,
                request: Request::Maximize(wanted_max),
            });
        }
    }

    fn on_mapping(&mut self, request: Mapping) {
        if request != Mapping::MODIFIER && request != Mapping::KEYBOARD {
            return;
        }
        self.keys.refresh(&self.conn);
        self.keys.forget_all();
        let bindings: Vec<(Chord, Action)> = self.desktop.config().bindings.iter().collect();
        self.keys.grab_chords(&self.conn, self.root, &bindings);
    }

    fn refresh_outputs(&mut self) {
        let events = self.diff_outputs();
        for event in events {
            self.apply(event);
        }
        self.refresh_reserved();
    }

    fn diff_outputs(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        if !self.randr {
            return events;
        }
        let enumerated = outputs::enumerate(&self.conn, self.root, self.screen_size);
        let fresh: BTreeMap<OutputId, Rect> = enumerated
            .iter()
            .map(|output| (output.id, output.logical))
            .collect();
        let mut primary: Option<OutputId> = None;
        for output in &enumerated {
            match self.output_state.get(&output.id) {
                Some(existing) => {
                    if *existing != output.logical {
                        events.push(Event::OutputResized {
                            output: output.id,
                            logical: output.logical,
                        });
                    }
                }
                None => events.push(Event::OutputAdded(output.clone())),
            }
            if output.primary {
                primary = Some(output.id);
            }
        }
        for id in self.output_state.keys() {
            if !fresh.contains_key(id) {
                events.push(Event::OutputRemoved(*id));
            }
        }
        self.output_state = fresh;
        if let Some(primary) = primary {
            let current = self
                .desktop
                .outputs()
                .iter()
                .find(|output| output.primary)
                .map(|output| output.id);
            if current != Some(primary) {
                events.push(Event::OutputPrimary(primary));
            }
        }
        events
    }

    fn refresh_reserved(&mut self) {
        let collected: Vec<[i32; 4]> = self
            .unmanaged
            .values()
            .filter_map(|found| found.strut)
            .collect();
        let outputs: Vec<(OutputId, Rect)> = self
            .desktop
            .outputs()
            .iter()
            .map(|output| (output.id, output.logical))
            .collect();
        if outputs.is_empty() {
            return;
        }
        let unions = struts::union(&collected, self.screen_size, &outputs);
        for (id, edges) in unions {
            let current = self.desktop.output(id).map(|found| found.reserved);
            if current != Some(edges) {
                self.apply(Event::OutputReserved {
                    output: id,
                    reserved: edges,
                });
            }
        }
    }

    fn apply(&mut self, event: Event) {
        let effects = self.desktop.apply(event);
        for effect in effects {
            self.execute(effect);
        }
        self.refresh_ewmh(false);
    }

    fn execute(&mut self, effect: Effect) {
        let atoms = self.atoms;
        match effect {
            Effect::Configure { window, rect } => self.configure(window, rect),
            Effect::State { window, flags } => {
                if let Some(client) = self.clients.get(&window) {
                    ewmh::set_net_wm_state(&self.conn, &atoms, client.window, &flags);
                }
            }
            Effect::Focus { window } => self.focus(window),
            Effect::Raise { window } => {
                if let Some(client) = self.clients.get(&window) {
                    let _ = x11rb::protocol::xproto::circulate_window(
                        &self.conn,
                        Circulate::LOWER_HIGHEST,
                        client.window,
                    );
                    self.raise_to_top(window);
                }
            }
            Effect::Show { window } => {
                if let Some(client) = self.clients.get(&window) {
                    let _ = map_window(&self.conn, client.window);
                }
            }
            Effect::Hide { window } => {
                if let Some(client) = self.clients.get_mut(&window) {
                    client.unmap_count += 1;
                    let target = client.window;
                    let _ = unmap_window(&self.conn, target);
                }
            }
            Effect::Close { window } => self.close(window),
            Effect::Workspace { .. } => {}
            Effect::Layout { workspace, layout } => {
                self.trace.emit(
                    "layout",
                    json!({ "workspace": workspace.0, "layout": layout.name() }),
                );
            }
            Effect::Bindings(chords) => {
                self.keys.grab_chords(&self.conn, self.root, &chords);
            }
            Effect::OutputFocus(_) => {}
            Effect::Launch(app) => self.launch(app),
            Effect::Shell(command) => {
                self.trace
                    .emit("shell", json!({ "command": command.name() }));
            }
            Effect::Session(command) => {
                self.trace
                    .emit("session", json!({ "command": command.name() }));
            }
            Effect::Reload => {
                self.trace.emit("reload", json!({}));
            }
            Effect::Config(outcome) => {
                let summary = match outcome {
                    ConfigOutcome::Accepted => "accepted".to_string(),
                    ConfigOutcome::Rejected(list) => format!("rejected {}", list.len()),
                    ConfigOutcome::Reset => "reset".to_string(),
                };
                self.trace.emit("config", json!({ "outcome": summary }));
            }
        }
    }

    fn configure(&mut self, id: WindowId, rect: Rect) {
        let Some(client) = self.clients.get(&id) else {
            return;
        };
        let target = client.window;
        let _ = configure_window(
            &self.conn,
            target,
            &ConfigureWindowAux::new()
                .x(rect.x)
                .y(rect.y)
                .width(rect.w.max(0) as u32)
                .height(rect.h.max(0) as u32),
        );
        if let Some(client) = self.clients.get_mut(&id) {
            client.rect = rect;
        }
        self.send_synthetic_configure(target, rect);
    }

    fn send_synthetic_configure(&self, window: Window, rect: Rect) {
        let event = ConfigureNotifyEvent {
            response_type: CONFIGURE_NOTIFY_EVENT | 0x80,
            sequence: 0,
            event: window,
            window,
            above_sibling: 0,
            x: i16::try_from(rect.x).unwrap_or(0),
            y: i16::try_from(rect.y).unwrap_or(0),
            width: u16::try_from(rect.w.max(0)).unwrap_or(u16::MAX),
            height: u16::try_from(rect.h.max(0)).unwrap_or(u16::MAX),
            border_width: 0,
            override_redirect: false,
        };
        let bytes = Into::<[u8; 32]>::into(event);
        let _ = send_event(&self.conn, false, window, EventMask::NO_EVENT, bytes);
    }

    fn focus(&mut self, window: Option<WindowId>) {
        match window {
            Some(id) => {
                let Some(client) = self.clients.get(&id) else {
                    return;
                };
                let target = client.window;
                let input = client.accepts_input_focus();
                let take_focus = client.take_focus;
                if input {
                    let _ = set_input_focus(
                        &self.conn,
                        InputFocus::POINTER_ROOT,
                        target,
                        self.last_timestamp,
                    );
                }
                if take_focus {
                    self.send_take_focus(target);
                }
            }
            None => {
                let _ = set_input_focus(
                    &self.conn,
                    InputFocus::POINTER_ROOT,
                    self.root,
                    self.last_timestamp,
                );
            }
        }
    }

    fn send_take_focus(&self, window: Window) {
        let atoms = self.atoms;
        let data = ClientMessageData::from([atoms.wm_take_focus, self.last_timestamp, 0, 0, 0]);
        let mut event = ClientMessageEvent::new(32, window, atoms.wm_protocols, data);
        event.response_type = CLIENT_MESSAGE_EVENT | 0x80;
        let bytes = Into::<[u8; 32]>::into(event);
        let _ = send_event(&self.conn, false, window, EventMask::NO_EVENT, bytes);
    }

    fn send_delete_window(&self, window: Window) {
        let atoms = self.atoms;
        let data = ClientMessageData::from([atoms.wm_delete_window, self.last_timestamp, 0, 0, 0]);
        let mut event = ClientMessageEvent::new(32, window, atoms.wm_protocols, data);
        event.response_type = CLIENT_MESSAGE_EVENT | 0x80;
        let bytes = Into::<[u8; 32]>::into(event);
        let _ = send_event(&self.conn, false, window, EventMask::NO_EVENT, bytes);
    }

    fn close(&mut self, id: WindowId) {
        let Some(client) = self.clients.get(&id) else {
            return;
        };
        let target = client.window;
        if client.delete_window {
            self.send_delete_window(target);
        } else {
            let _ = kill_client(&self.conn, target);
        }
    }

    fn raise_to_top(&mut self, id: WindowId) {
        self.stacking.retain(|found| *found != id);
        self.stacking.push(id);
    }

    fn launch(&mut self, app: App) {
        let config = self.desktop.config();
        let desktop_id = match app {
            App::Terminal => config.apps.terminal.as_deref(),
            App::Files => config.apps.files.as_deref(),
            App::Browser => config.apps.browser.as_deref(),
        };
        let Some(desktop_id) = desktop_id.filter(|id| valid_desktop_id(id)) else {
            self.trace
                .emit("launch", json!({ "app": app.name(), "status": "rejected" }));
            return;
        };
        match Command::new("gtk-launch")
            .arg(desktop_id)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => {
                self.children.push(child);
                self.trace.emit(
                    "launch",
                    json!({ "app": app.name(), "desktop": desktop_id }),
                );
            }
            Err(error) => {
                let note = self.catalog.format(
                    "launch.failed",
                    &[("application", desktop_id), ("error", &error.to_string())],
                );
                self.trace.message("launch", &note);
            }
        }
    }

    fn adopt_children(&mut self) {
        let Ok(cookie) = query_tree(&self.conn, self.root) else {
            return;
        };
        let Ok(tree) = cookie.reply() else {
            return;
        };
        for child in tree.children {
            let attributes = get_window_attributes(&self.conn, child)
                .ok()
                .and_then(|cookie| cookie.reply().ok());
            let Some(attributes) = attributes else {
                continue;
            };
            if attributes.override_redirect || attributes.map_state != MapState::VIEWABLE {
                continue;
            }
            let id = WindowId(u64::from(child));
            if self.clients.contains_key(&id) || self.unmanaged.contains_key(&id) {
                continue;
            }
            let atoms = self.atoms;
            let types = hints::read_window_type(&self.conn, child, atoms.net_wm_window_type)
                .unwrap_or_default();
            if self.unmanaged_type(&types) {
                self.adopt_unmanaged(child);
            } else {
                self.manage(child);
            }
        }
    }

    fn refresh_ewmh(&mut self, force: bool) {
        let atoms = self.atoms;
        let client_list: Vec<u64> = self
            .order
            .iter()
            .copied()
            .filter(|id| self.clients.contains_key(id))
            .map(|id| id.0)
            .collect();
        let stacking: Vec<u64> = self
            .stacking
            .iter()
            .copied()
            .filter(|id| self.clients.contains_key(id))
            .map(|id| id.0)
            .collect();
        let mut workspaces: Vec<&satuk::workspace::Workspace> = self
            .desktop
            .workspaces()
            .iter()
            .filter(|workspace| workspace.number > 0)
            .collect();
        workspaces.sort_by_key(|workspace| workspace.number);
        let names: Vec<String> = workspaces
            .iter()
            .map(|workspace| workspace.name.clone())
            .collect();
        let count = workspaces.len() as u32;
        let primary = self
            .desktop
            .outputs()
            .iter()
            .find(|output| output.primary)
            .or_else(|| self.desktop.outputs().first());
        let current = primary
            .and_then(|output| self.desktop.active_workspace(output.id))
            .and_then(|active| {
                workspaces
                    .iter()
                    .position(|workspace| workspace.id == active)
            })
            .map_or(0, |index| index as u32);
        let work_area = primary.map_or(Rect::default(), |output| output.work_area());
        let viewport = primary
            .map(|output| output.logical.origin())
            .unwrap_or_default();
        let active = self
            .desktop
            .focus()
            .window
            .map(|window| window.0)
            .unwrap_or(0);
        if force || self.cache.client_list != client_list || self.cache.stacking != stacking {
            let windows: Vec<Window> = client_list.iter().map(|id| *id as u32).collect();
            ewmh::set_client_list(&self.conn, &atoms, self.root, &windows);
            self.cache.client_list = client_list;
            self.cache.stacking = stacking;
        }
        if force
            || self.cache.desktops != count
            || self.cache.current != current
            || self.cache.work_area != work_area
            || self.cache.names != names
        {
            ewmh::set_desktop_state(
                &self.conn,
                &atoms,
                self.root,
                ewmh::RootState {
                    count,
                    current,
                    work_area: (work_area.x, work_area.y, work_area.w, work_area.h),
                    viewport: (viewport.x, viewport.y),
                    names: names.clone(),
                },
            );
            self.cache.desktops = count;
            self.cache.current = current;
            self.cache.work_area = work_area;
            self.cache.names = names;
        }
        if force || self.cache.active != active {
            ewmh::set_active_window(
                &self.conn,
                &atoms,
                self.root,
                if active == 0 {
                    None
                } else {
                    Some(active as u32)
                },
            );
            self.cache.active = active;
        }
        let mut wanted: BTreeMap<WindowId, u32> = BTreeMap::new();
        for id in self.clients.keys() {
            let Some(found) = self.desktop.window(*id) else {
                continue;
            };
            let index = if found.flags.sticky {
                current
            } else {
                workspaces
                    .iter()
                    .position(|workspace| workspace.id == found.workspace)
                    .map_or(current, |index| index as u32)
            };
            wanted.insert(*id, index);
        }
        let mut updates = Vec::new();
        for (id, index) in &wanted {
            if self.cache.desktop_index.get(id) != Some(index) {
                updates.push((*id, *index));
            }
        }
        for (id, index) in updates {
            if let Some(client) = self.clients.get(&id) {
                ewmh::set_desktop_index(&self.conn, &atoms, client.window, index);
            }
            self.cache.desktop_index.insert(id, index);
        }
        self.cache
            .desktop_index
            .retain(|id, _| self.clients.contains_key(id));
    }

    fn shutdown(&mut self) {
        let atoms = self.atoms;
        if self.exit_code == 3 {
            let note = self
                .catalog
                .format("wm.lost", &[("display", self.display.as_str())]);
            self.trace.message("wm.lost", &note);
        }
        for id in self.signal_ids.drain(..) {
            signal_hook::low_level::unregister(id);
        }
        self.keys.release_all(&self.conn, self.root);
        for client in self.clients.values() {
            let _ = ungrab_button(&self.conn, ButtonIndex::ANY, client.window, ModMask::ANY);
            ewmh::clear_client_properties(&self.conn, &atoms, client.window);
        }
        let _ = destroy_window(&self.conn, self.check);
        for _ in 0..3 {
            ewmh::clear_root_properties(&self.conn, &atoms, self.root);
            let _ = set_selection_owner(&self.conn, 0u32, atoms.wm_s, self.last_timestamp);
            let _ = self.conn.flush();
            let released = get_selection_owner(&self.conn, atoms.wm_s)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .map(|reply| reply.owner)
                .unwrap_or(0);
            let restored = get_property(
                &self.conn,
                false,
                self.root,
                atoms.net_supporting_wm_check,
                0u32,
                0,
                4,
            )
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| reply.value.is_empty())
            .unwrap_or(true);
            if released == 0 && restored {
                break;
            }
        }
        let note = self.catalog.text("shutdown.done");
        self.trace.emit("shutdown", json!({ "message": note }));
        let _ = self.conn.flush();
    }
}
