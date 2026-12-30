#![allow(dead_code)]

use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use satukx11::atoms::Atoms;
use satukx11::hints;
use x11rb::connection::Connection;
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::randr;
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::protocol::xproto::{
    CLIENT_MESSAGE_EVENT, ChangeWindowAttributesAux, ClientMessageData, ClientMessageEvent,
    CreateWindowAux, EventMask, PropMode, WindowClass, change_window_attributes, create_window,
    intern_atom,
};
use x11rb::protocol::xproto::{KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
use x11rb::protocol::xtest;
use x11rb::rust_connection::RustConnection;

static NEXT_DISPLAY: AtomicU32 = AtomicU32::new(200);

pub const WIDTH: i32 = 1366;
pub const HEIGHT: i32 = 768;
pub const TIMEOUT: Duration = Duration::from_secs(15);

pub const KEYSYM_SUPER_L: u32 = 0xffeb;
pub const KEYSYM_SHIFT_L: u32 = 0xffe1;
pub const KEYSYM_SPACE: u32 = 0x0020;
pub const KEYSYM_LEFT: u32 = 0xff51;
pub const KEYSYM_ONE: u32 = 0x0031;
pub const KEYSYM_TWO: u32 = 0x0032;

pub struct Display {
    pub number: u32,
    child: Child,
    lock: Option<std::fs::File>,
}

fn lock_path(number: u32) -> PathBuf {
    PathBuf::from(format!("/tmp/satuk-x11-test-display-{number}.lock"))
}

impl Display {
    pub fn start() -> Display {
        loop {
            let number = NEXT_DISPLAY.fetch_add(1, Ordering::SeqCst);
            if PathBuf::from(format!("/tmp/.X11-unix/X{number}")).exists() {
                continue;
            }
            let lock = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(lock_path(number));
            let Ok(lock) = lock else {
                continue;
            };
            let mut child = Command::new("Xvfb")
                .arg(format!(":{number}"))
                .arg("-screen")
                .arg("0")
                .arg(format!("{WIDTH}x{HEIGHT}x24"))
                .arg("-nolisten")
                .arg("tcp")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn Xvfb");
            let ready = Instant::now();
            let mut connected = false;
            while ready.elapsed() < TIMEOUT {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    break;
                }
                if RustConnection::connect(Some(&format!(":{number}"))).is_ok() {
                    connected = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            if connected {
                return Display {
                    number,
                    child,
                    lock: Some(lock),
                };
            }
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(lock_path(number));
        }
    }

    pub fn name(&self) -> String {
        format!(":{}", self.number)
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.lock.take();
        let _ = std::fs::remove_file(lock_path(self.number));
    }
}

pub struct Manager {
    pub pid: u32,
    child: Child,
    stderr: Option<std::process::ChildStderr>,
}

impl Manager {
    pub fn start(display: &Display, language: Option<&str>) -> Manager {
        Manager::start_with(display, language, &[])
    }

    pub fn start_with(display: &Display, language: Option<&str>, vars: &[(&str, &str)]) -> Manager {
        let mut command = Command::new(env!("CARGO_BIN_EXE_satuk-x11"));
        command
            .env("DISPLAY", display.name())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if let Some(language) = language {
            command.env("LANG", language);
        }
        for (name, value) in vars {
            command.env(name, value);
        }
        let mut child = command.spawn().expect("spawn satuk-x11");
        let stderr = child.stderr.take();
        let pid = child.id();
        Manager { pid, child, stderr }
    }

    pub fn drain_output(&mut self, deadline: Duration) -> String {
        let mut output = String::new();
        let Some(mut pipe) = self.stderr.take() else {
            return output;
        };
        let (sender, receiver) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            loop {
                match pipe.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => {
                        if sender.send(buffer[..count].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(ref error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        });
        let started = Instant::now();
        while started.elapsed() < deadline {
            match receiver.recv_timeout(Duration::from_millis(50)) {
                Ok(chunk) => output.push_str(&String::from_utf8_lossy(&chunk)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        output
    }

    pub fn terminate(&mut self) -> Option<std::process::ExitStatus> {
        let _ = terminate_process(self.pid);
        let started = Instant::now();
        while started.elapsed() < TIMEOUT {
            match self.child.try_wait() {
                Ok(Some(status)) => return Some(status),
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(_) => break,
            }
        }
        let _ = self.child.kill();
        self.child.wait().ok()
    }

    pub fn exit_status(&mut self) -> Option<std::process::ExitStatus> {
        let started = Instant::now();
        while started.elapsed() < TIMEOUT {
            match self.child.try_wait() {
                Ok(Some(status)) => return Some(status),
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(_) => break,
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        None
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn terminate_process(pid: u32) -> std::io::Result<()> {
    use rustix::process::{Pid, Signal, kill_process};
    let Some(pid) = Pid::from_raw(pid as i32) else {
        return Ok(());
    };
    kill_process(pid, Signal::TERM).map_err(std::io::Error::from)
}

pub fn connect(display: &Display) -> (RustConnection, usize) {
    let started = Instant::now();
    loop {
        match RustConnection::connect(Some(&display.name())) {
            Ok(connected) => return connected,
            Err(error) => {
                if started.elapsed() >= TIMEOUT {
                    panic!("connect to test display: {error}");
                }
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub fn wait_for(mut predicate: impl FnMut() -> bool, deadline: Duration) -> bool {
    let started = Instant::now();
    while started.elapsed() < deadline {
        if predicate() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    predicate()
}

pub fn intern_atoms(conn: &RustConnection, screen: usize) -> Atoms {
    Atoms::intern(conn, screen).expect("intern atoms")
}

pub fn selection_owner(conn: &RustConnection, selection: u32) -> u32 {
    conn.get_selection_owner(selection)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| reply.owner)
        .unwrap_or(0)
}

pub struct TestWindow {
    pub id: u32,
}

pub fn create_client_window(
    conn: &RustConnection,
    screen: usize,
    class: Option<(&str, &str)>,
    transient_for: Option<u32>,
    minimum: Option<(i32, i32)>,
    delete_window: bool,
) -> TestWindow {
    let setup = conn.setup();
    let screen_info = &setup.roots[screen];
    let root = screen_info.root;
    let id = conn.generate_id().expect("window id");
    create_window(
        conn,
        screen_info.root_depth,
        id,
        root,
        -2,
        -2,
        100,
        100,
        0,
        WindowClass::INPUT_OUTPUT,
        screen_info.root_visual,
        &CreateWindowAux::new().background_pixel(screen_info.white_pixel),
    )
    .expect("create window");
    if let Some((instance, class_name)) = class {
        let mut data = Vec::new();
        data.extend_from_slice(instance.as_bytes());
        data.push(0);
        data.extend_from_slice(class_name.as_bytes());
        data.push(0);
        let atom = intern_atom(conn, false, b"WM_CLASS")
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| reply.atom)
            .unwrap_or(0);
        let _ = conn.change_property(
            PropMode::REPLACE,
            id,
            atom,
            x11rb::protocol::xproto::AtomEnum::STRING,
            8,
            data.len() as u32,
            &data,
        );
    }
    if let Some(parent) = transient_for {
        let atom = intern_atom(conn, false, b"WM_TRANSIENT_FOR")
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| reply.atom)
            .unwrap_or(0);
        let _ = conn.change_property(
            PropMode::REPLACE,
            id,
            atom,
            x11rb::protocol::xproto::AtomEnum::WINDOW,
            32,
            1,
            &parent.to_ne_bytes(),
        );
    }
    if let Some((width, height)) = minimum {
        let atom = intern_atom(conn, false, b"WM_NORMAL_HINTS")
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| reply.atom)
            .unwrap_or(0);
        let data = hints::normal_hints_bytes((width, height));
        let _ = conn.change_property(
            PropMode::REPLACE,
            id,
            atom,
            x11rb::protocol::xproto::AtomEnum::CARDINAL,
            32,
            18,
            &data,
        );
    }
    if delete_window {
        let protocols = intern_atom(conn, false, b"WM_PROTOCOLS")
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| reply.atom)
            .unwrap_or(0);
        let delete = intern_atom(conn, false, b"WM_DELETE_WINDOW")
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| reply.atom)
            .unwrap_or(0);
        let _ = conn.change_property(
            PropMode::REPLACE,
            id,
            protocols,
            x11rb::protocol::xproto::AtomEnum::ATOM,
            32,
            1,
            &delete.to_ne_bytes(),
        );
    }
    let mask = ChangeWindowAttributesAux::new()
        .event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY);
    let _ = change_window_attributes(conn, id, &mask);
    TestWindow { id }
}

pub fn set_window_type(conn: &RustConnection, window: u32, name: &str) {
    let type_atom = intern_atom(conn, false, b"_NET_WM_WINDOW_TYPE")
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| reply.atom)
        .expect("window type atom");
    let value = intern_atom(conn, false, name.as_bytes())
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| reply.atom)
        .expect("window type value");
    let _ = conn.change_property(
        PropMode::REPLACE,
        window,
        type_atom,
        x11rb::protocol::xproto::AtomEnum::ATOM,
        32,
        1,
        &value.to_ne_bytes(),
    );
    let _ = conn.flush();
}

pub fn set_strut(conn: &RustConnection, window: u32, left: i32, right: i32, top: i32, bottom: i32) {
    let atom = intern_atom(conn, false, b"_NET_WM_STRUT_PARTIAL")
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| reply.atom)
        .expect("strut atom");
    let values = [
        left.max(0) as u32,
        right.max(0) as u32,
        top.max(0) as u32,
        bottom.max(0) as u32,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
    ];
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for value in values {
        bytes.extend_from_slice(&value.to_ne_bytes());
    }
    let _ = conn.change_property(
        PropMode::REPLACE,
        window,
        atom,
        x11rb::protocol::xproto::AtomEnum::CARDINAL,
        32,
        12,
        &bytes,
    );
    let _ = conn.flush();
}

pub fn map(conn: &RustConnection, id: u32) {
    conn.map_window(id).expect("map window");
}

pub fn send_root_message(
    conn: &RustConnection,
    root: u32,
    target: u32,
    type_: u32,
    data: [u32; 5],
) {
    let mut message = ClientMessageEvent::new(32, target, type_, ClientMessageData::from(data));
    message.response_type = CLIENT_MESSAGE_EVENT | 0x80;
    conn.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        Into::<[u8; 32]>::into(message),
    )
    .expect("send root message");
    let _ = conn.flush();
}

pub fn send_client_message(conn: &RustConnection, target: u32, type_: u32, data: [u32; 5]) {
    let mut message = ClientMessageEvent::new(32, target, type_, ClientMessageData::from(data));
    message.response_type = CLIENT_MESSAGE_EVENT | 0x80;
    conn.send_event(
        false,
        target,
        EventMask::NO_EVENT,
        Into::<[u8; 32]>::into(message),
    )
    .expect("send client message");
    let _ = conn.flush();
}

pub fn wait_client_message(conn: &RustConnection, window: u32, type_: u32) -> Option<[u32; 5]> {
    let started = Instant::now();
    while started.elapsed() < TIMEOUT {
        loop {
            let event = match conn.poll_for_event() {
                Ok(Some(event)) => event,
                Ok(None) => break,
                Err(_) => return None,
            };
            if let XEvent::ClientMessage(message) = event
                && message.window == window
                && message.type_ == type_
            {
                return Some(message.data.as_data32());
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

pub fn property_u32(conn: &RustConnection, window: u32, atom: u32) -> Vec<u32> {
    let reply = conn
        .get_property(false, window, atom, 0u32, 0, 256)
        .ok()
        .and_then(|cookie| cookie.reply().ok());
    let Some(reply) = reply.filter(|reply| reply.format == 32) else {
        return Vec::new();
    };
    reply
        .value
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| u32::from_ne_bytes(*chunk))
        .collect()
}

pub fn geometry(conn: &RustConnection, window: u32) -> (i32, i32, i32, i32) {
    let reply = conn
        .get_geometry(window)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .expect("geometry");
    (
        i32::from(reply.x),
        i32::from(reply.y),
        i32::from(reply.width),
        i32::from(reply.height),
    )
}

pub fn wait_geometry(conn: &RustConnection, window: u32, expected: (i32, i32, i32, i32)) -> bool {
    wait_for(
        || {
            conn.get_geometry(window)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .map(|reply| {
                    (
                        i32::from(reply.x),
                        i32::from(reply.y),
                        i32::from(reply.width),
                        i32::from(reply.height),
                    ) == expected
                })
                .unwrap_or(false)
        },
        TIMEOUT,
    )
}

pub fn is_mapped(conn: &RustConnection, window: u32) -> bool {
    conn.get_window_attributes(window)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| reply.map_state == x11rb::protocol::xproto::MapState::VIEWABLE)
        .unwrap_or(false)
}

pub fn client_list(conn: &RustConnection, root: u32, atoms: &Atoms) -> Vec<u32> {
    property_u32(conn, root, atoms.net_client_list)
}

pub fn wait_client_list(
    conn: &RustConnection,
    root: u32,
    atoms: &Atoms,
    expected: usize,
) -> Vec<u32> {
    wait_for(|| client_list(conn, root, atoms).len() == expected, TIMEOUT);
    client_list(conn, root, atoms)
}

pub fn enumerate_outputs(conn: &RustConnection, root: u32) -> Vec<(u32, i32, i32, i32, i32)> {
    let resources = match randr::get_screen_resources(conn, root)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
    {
        Some(resources) => resources,
        None => return Vec::new(),
    };
    let timestamp = resources.config_timestamp;
    let mut found = Vec::new();
    for id in resources.outputs {
        let info = match randr::get_output_info(conn, id, timestamp)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        {
            Some(info) => info,
            None => continue,
        };
        if info.connection != randr::Connection::CONNECTED {
            continue;
        }
        let crtc = if info.crtc != 0 {
            info.crtc
        } else {
            continue;
        };
        let geometry = match randr::get_crtc_info(conn, crtc, timestamp)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        {
            Some(geometry) => geometry,
            None => continue,
        };
        found.push((
            id,
            i32::from(geometry.x),
            i32::from(geometry.y),
            i32::from(geometry.width),
            i32::from(geometry.height),
        ));
    }
    found
}

pub fn keycode_for_keysym(conn: &RustConnection, keysym: u32) -> Option<u8> {
    let setup = conn.setup();
    let min = setup.min_keycode;
    let max = setup.max_keycode;
    let count = max - min + 1;
    let reply = conn
        .get_keyboard_mapping(min, count)
        .ok()
        .and_then(|cookie| cookie.reply().ok())?;
    let per = usize::from(reply.keysyms_per_keycode.max(1));
    for (index, chunk) in reply.keysyms.chunks(per).enumerate() {
        if chunk.contains(&keysym) {
            return Some(min + index as u8);
        }
    }
    None
}

pub struct KeySender {
    conn: RustConnection,
    root: u32,
}

impl KeySender {
    pub fn new(conn: RustConnection, root: u32) -> KeySender {
        KeySender { conn, root }
    }

    pub fn press_release(&self, keysyms: &[u32]) {
        let mut pressed = Vec::new();
        for keysym in keysyms {
            if let Some(keycode) = keycode_for_keysym(&self.conn, *keysym) {
                let _ =
                    xtest::fake_input(&self.conn, KEY_PRESS_EVENT, keycode, 0, self.root, 0, 0, 0);
                pressed.push(keycode);
            }
        }
        for keycode in pressed.iter().rev() {
            let _ = xtest::fake_input(
                &self.conn,
                KEY_RELEASE_EVENT,
                *keycode,
                0,
                self.root,
                0,
                0,
                0,
            );
        }
        let _ = self.conn.flush();
    }
}
