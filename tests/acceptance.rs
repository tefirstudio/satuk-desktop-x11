mod support;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use satuk::bindings::Action;
use satuk::ipc::{self, Client};
use satuk::protocol::{Body, Command, Notice, Reply, WindowOp};
use satuk::window::WindowId;
use serde::Deserialize;
use support::{
    Display, Manager, TIMEOUT, client_list, create_client_window, geometry, intern_atoms, map,
    property_u32, wait_for,
};
use x11rb::connection::Connection as _;
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::protocol::xproto::{
    ChangeWindowAttributesAux, ClientMessageData, ClientMessageEvent, ConfigureWindowAux,
    EventMask, KEY_PRESS_EVENT, KEY_RELEASE_EVENT, change_window_attributes, configure_window,
};
use x11rb::protocol::xtest;
use x11rb::rust_connection::RustConnection;

const SHIFT_L: u32 = 0xffe1;
const CONTROL_L: u32 = 0xffe3;
const SHIFT_MASK: u16 = 0x1;
const RESIZE_WIDTH: u32 = 640;
const RESIZE_HEIGHT: u32 = 400;
const CLOSE_WAIT: Duration = Duration::from_secs(20);

const GBREVE_LOWER: u32 = 0x02bb;
const IABOVEDOT: u32 = 0x02a9;
const IDOTLESS: u32 = 0x02b9;
const SCEDILLA_LOWER: u32 = 0x01ba;

const NAMED_KEYS: &[(u32, &str, Option<char>)] = &[
    (SHIFT_L, "Shift_L", None),
    (0xffe2, "Shift_R", None),
    (CONTROL_L, "Control_L", None),
    (0xffe4, "Control_R", None),
    (GBREVE_LOWER, "ğ", Some('\u{011f}')),
    (IABOVEDOT, "İ", Some('\u{0130}')),
    (IDOTLESS, "ı", Some('\u{0131}')),
    (SCEDILLA_LOWER, "ş", Some('\u{015f}')),
    (0x0020, "space", Some(' ')),
    (0x0021, "exclam", Some('!')),
    (0x002b, "plus", Some('+')),
    (0x002c, "comma", Some(',')),
    (0x002d, "minus", Some('-')),
    (0x002e, "period", Some('.')),
    (0x002f, "slash", Some('/')),
    (0x003d, "equal", Some('=')),
];

struct Planned {
    pressed: bool,
    keysym: u32,
    pause: Duration,
}

struct Mapping {
    min: u32,
    per: usize,
    keysyms: Vec<u32>,
}

fn keyboard_mapping(conn: &RustConnection) -> Mapping {
    let setup = conn.setup();
    let min = setup.min_keycode;
    let count = setup
        .max_keycode
        .saturating_sub(setup.min_keycode)
        .saturating_add(1);
    let reply = conn
        .get_keyboard_mapping(min, count)
        .expect("keyboard mapping")
        .reply()
        .expect("keyboard mapping reply");
    Mapping {
        min: u32::from(min),
        per: usize::from(reply.keysyms_per_keycode.max(1)),
        keysyms: reply.keysyms,
    }
}

impl Mapping {
    fn columns_for(&self, keycode: u32) -> Option<&[u32]> {
        if keycode < self.min {
            return None;
        }
        let index = (keycode - self.min) as usize;
        let start = index.checked_mul(self.per)?;
        let end = start.checked_add(self.per)?;
        self.keysyms.get(start..end)
    }

    fn keysym_for_keycode(&self, keycode: u32, shifted: bool) -> Option<u32> {
        let columns = self.columns_for(keycode)?;
        if shifted && self.per >= 2 && columns[1] != 0 {
            return Some(columns[1]);
        }
        if columns[0] != 0 {
            return Some(columns[0]);
        }
        None
    }

    fn resolve(&self, keysym: u32) -> Option<(u32, bool)> {
        let count = (self.keysyms.len() / self.per) as u32;
        for keycode in self.min..self.min + count {
            let columns = self.columns_for(keycode)?;
            for (column, found) in columns.iter().take(2).enumerate() {
                if *found == keysym {
                    return Some((keycode, column == 1));
                }
            }
        }
        None
    }
}

fn keysym_for_char(character: char) -> Option<u32> {
    let codepoint = character as u32;
    if (0x20..=0x7e).contains(&codepoint) || (0xa0..=0xff).contains(&codepoint) {
        return Some(codepoint);
    }
    NAMED_KEYS
        .iter()
        .find(|entry| entry.2 == Some(character))
        .map(|entry| entry.0)
}

fn name_for_keysym(keysym: u32) -> String {
    if let Some((_, name, _)) = NAMED_KEYS.iter().find(|entry| entry.0 == keysym) {
        return (*name).to_string();
    }
    if (0x21..=0x7e).contains(&keysym) || (0xa0..=0xff).contains(&keysym) {
        return char::from_u32(keysym)
            .map(|character| character.to_string())
            .unwrap_or_else(|| format!("keysym-0x{keysym:x}"));
    }
    if (0x100_0000..=0x1ff_ffff).contains(&keysym)
        && let Some(character) = char::from_u32(keysym - 0x100_0000)
    {
        return character.to_string();
    }
    format!("keysym-0x{keysym:x}")
}

fn push(plan: &mut Vec<Planned>, pressed: bool, keysym: u32, pause: Duration) {
    plan.push(Planned {
        pressed,
        keysym,
        pause,
    });
}

fn plan_text(plan: &mut Vec<Planned>, unsupported: &mut Vec<char>, text: &str, mapping: &Mapping) {
    for character in text.chars() {
        let Some(canonical) = keysym_for_char(character) else {
            unsupported.push(character);
            continue;
        };
        let unicode = 0x100_0000 + character as u32;
        let resolved = mapping
            .resolve(canonical)
            .map(|_| canonical)
            .or_else(|| mapping.resolve(unicode).map(|_| unicode));
        match resolved {
            Some(keysym) if mapping.resolve(keysym).is_some_and(|(_, shift)| shift) => {
                push(plan, true, SHIFT_L, Duration::ZERO);
                push(plan, true, keysym, Duration::ZERO);
                push(plan, false, keysym, Duration::ZERO);
                push(plan, false, SHIFT_L, Duration::ZERO);
            }
            Some(keysym) => {
                push(plan, true, keysym, Duration::ZERO);
                push(plan, false, keysym, Duration::ZERO);
            }
            None => unsupported.push(character),
        }
    }
}

fn plan_chord(plan: &mut Vec<Planned>, keysym: u32, shift: bool, control: bool, mapping: &Mapping) {
    if mapping.resolve(keysym).is_none() {
        return;
    }
    if control {
        push(plan, true, CONTROL_L, Duration::ZERO);
    }
    if shift {
        push(plan, true, SHIFT_L, Duration::ZERO);
    }
    push(plan, true, keysym, Duration::ZERO);
    push(plan, false, keysym, Duration::ZERO);
    if shift {
        push(plan, false, SHIFT_L, Duration::ZERO);
    }
    if control {
        push(plan, false, CONTROL_L, Duration::ZERO);
    }
}

fn plan_hold(plan: &mut Vec<Planned>, keysym: u32, hold: Duration, mapping: &Mapping) {
    if mapping.resolve(keysym).is_none() {
        return;
    }
    push(plan, true, keysym, hold);
    push(plan, false, keysym, Duration::ZERO);
}

fn plan_gap(plan: &mut [Planned], gap: Duration) {
    if let Some(last) = plan.last_mut() {
        last.pause += gap;
    }
}

fn build_plan(mapping: &Mapping) -> (Vec<Planned>, Vec<char>) {
    let mut plan = Vec::new();
    let mut unsupported = Vec::new();
    plan_text(&mut plan, &mut unsupported, "ığuşöç+!", mapping);
    plan_gap(&mut plan, Duration::from_millis(30));
    plan_text(&mut plan, &mut unsupported, "İIıi", mapping);
    plan_gap(&mut plan, Duration::from_millis(30));
    plan_text(&mut plan, &mut unsupported, "Hello, Satuk! 123", mapping);
    plan_gap(&mut plan, Duration::from_millis(25));
    plan_chord(&mut plan, 0x41, true, false, mapping);
    plan_gap(&mut plan, Duration::from_millis(20));
    plan_chord(&mut plan, 0x53, true, false, mapping);
    plan_gap(&mut plan, Duration::from_millis(20));
    plan_chord(&mut plan, 0x73, false, true, mapping);
    plan_gap(&mut plan, Duration::from_millis(20));
    plan_chord(&mut plan, 0x54, true, true, mapping);
    plan_gap(&mut plan, Duration::from_millis(25));
    plan_hold(&mut plan, 0x66, Duration::from_millis(4), mapping);
    plan_gap(&mut plan, Duration::from_millis(12));
    plan_hold(&mut plan, 0x67, Duration::from_millis(16), mapping);
    plan_gap(&mut plan, Duration::from_millis(8));
    plan_hold(&mut plan, 0x68, Duration::from_millis(35), mapping);
    plan_gap(&mut plan, Duration::from_millis(18));
    for keysym in [0x6a, 0x6b, 0x6c] {
        if mapping.resolve(keysym).is_some() {
            push(&mut plan, true, keysym, Duration::from_millis(2));
        }
    }
    for keysym in [0x6c, 0x6b, 0x6a] {
        if mapping.resolve(keysym).is_some() {
            push(&mut plan, false, keysym, Duration::from_millis(2));
        }
    }
    plan_gap(&mut plan, Duration::from_millis(30));
    plan_hold(&mut plan, 0x6d, Duration::from_millis(300), mapping);
    (plan, unsupported)
}

#[derive(Debug, Clone, Copy, Default)]
struct Counts {
    missing: usize,
    extra: usize,
    stuck: usize,
    duplicate: usize,
}

fn compare_counts(expected: &[(bool, String)], observed: &[(bool, String)]) -> Counts {
    let mut counts = Counts::default();
    let mut expected_totals: BTreeMap<(bool, String), usize> = BTreeMap::new();
    let mut expected_remaining: BTreeMap<(bool, String), usize> = BTreeMap::new();
    let mut observed_totals: BTreeMap<(bool, String), usize> = BTreeMap::new();
    let mut surplus: BTreeMap<(bool, String), usize> = BTreeMap::new();
    for (pressed, keysym) in expected {
        let key = (*pressed, keysym.clone());
        *expected_totals.entry(key.clone()).or_default() += 1;
        *expected_remaining.entry(key).or_default() += 1;
    }
    for (pressed, keysym) in observed {
        let key = (*pressed, keysym.clone());
        *observed_totals.entry(key.clone()).or_default() += 1;
    }
    for (key, seen) in &observed_totals {
        let wanted = expected_totals.get(key).copied().unwrap_or(0);
        surplus.insert(key.clone(), seen.saturating_sub(wanted));
    }
    let mut previous: Option<(bool, String)> = None;
    for (pressed, keysym) in observed {
        let key = (*pressed, keysym.clone());
        if expected_remaining.get(&key).copied().unwrap_or(0) > 0 {
            *expected_remaining.get_mut(&key).expect("known key") -= 1;
        } else {
            let adjacent = previous.as_ref() == Some(&key);
            let budget = surplus.get_mut(&key).copied().unwrap_or(0);
            if adjacent && budget > 0 {
                surplus.insert(key.clone(), budget - 1);
                counts.duplicate += 1;
            } else {
                counts.extra += 1;
            }
        }
        previous = Some(key);
    }
    for (key, wanted) in &expected_totals {
        let seen = observed_totals.get(key).copied().unwrap_or(0);
        if *wanted > seen {
            counts.missing += wanted - seen;
        }
    }
    for (key, wanted) in &expected_totals {
        if !key.0 {
            continue;
        }
        let presses = expected_totals
            .get(&(true, key.1.clone()))
            .copied()
            .unwrap_or(0);
        if presses == *wanted {
            let seen_presses = observed_totals
                .get(&(true, key.1.clone()))
                .copied()
                .unwrap_or(0);
            let seen_releases = observed_totals.get(key).copied().unwrap_or(0);
            if seen_presses > seen_releases {
                counts.stuck += seen_presses - seen_releases;
            }
        }
    }
    counts
}

fn runtime_dir(display: &Display) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "satuk-x11-acceptance-{}-{}",
        std::process::id(),
        display.number
    ));
    fs::create_dir_all(&path).expect("runtime dir");
    path
}

fn namespaced_socket(rt: &Path) -> PathBuf {
    ipc::socket_path(|name| match name {
        "XDG_RUNTIME_DIR" => Some(rt.display().to_string()),
        "SATUK_NAMESPACE" => Some("acceptance".to_string()),
        _ => None,
    })
    .expect("socket path")
}

fn derived_socket(rt: &Path, display: &Display) -> PathBuf {
    ipc::socket_path(|name| match name {
        "XDG_RUNTIME_DIR" => Some(rt.display().to_string()),
        "DISPLAY" => Some(display.name()),
        _ => None,
    })
    .expect("derived socket path")
}

fn start_manager(display: &Display, rt: &Path) -> Manager {
    let config = rt.join("config");
    Manager::start_with(
        display,
        None,
        &[
            ("XDG_RUNTIME_DIR", rt.to_str().expect("runtime dir path")),
            ("SATUK_NAMESPACE", "acceptance"),
            ("XDG_CONFIG_HOME", config.to_str().expect("config path")),
        ],
    )
}

fn connect_client(socket: &Path) -> Client {
    let started = Instant::now();
    loop {
        match Client::connect(socket) {
            Ok(client) => return client,
            Err(_) if started.elapsed() < TIMEOUT => thread::sleep(Duration::from_millis(20)),
            Err(error) => panic!("connect to the manager socket: {error}"),
        }
    }
}

fn request(client: &mut Client, command: Command) -> Body {
    match client.request(command) {
        Ok(Reply::Ok { body, .. }) => body,
        Ok(Reply::Error { code, message, .. }) => panic!("request failed: {code}: {message}"),
        Err(error) => panic!("request transport failed: {error}"),
    }
}

struct Demo {
    child: Child,
    log: PathBuf,
}

impl Drop for Demo {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn demo_binary() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("SATUK_DEMO_BIN") {
        let path = PathBuf::from(path);
        if path.exists() {
            return Some(path);
        }
        return None;
    }
    None
}

fn spawn_demo(binary: &Path, display: &Display, rt: &Path) -> Demo {
    let log = rt.join("demo-events.jsonl");
    let child = std::process::Command::new(binary)
        .args([
            "x11",
            "--title",
            "Acceptance",
            "--seconds",
            "60",
            "--log",
            log.to_str().expect("demo log path"),
        ])
        .env("DISPLAY", display.name())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn satuk-demo");
    Demo { child, log }
}

#[derive(Deserialize)]
struct DemoLine {
    event: String,
    #[serde(default)]
    phase: Option<String>,
    #[serde(default)]
    keysym: Option<String>,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    code: Option<i32>,
    #[serde(default)]
    window: Option<u64>,
    timestamp_ns: u64,
}

fn read_lines(log: &Path) -> Vec<DemoLine> {
    fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn wait_map(log: &Path) -> u64 {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(found) = read_lines(log).into_iter().find(|line| line.event == "map") {
            return found.window.expect("map window");
        }
        if Instant::now() >= deadline {
            panic!("the demo window did not map");
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn wait_exit(demo: &mut Demo) -> Option<i32> {
    let started = Instant::now();
    loop {
        match demo.child.try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) if started.elapsed() < CLOSE_WAIT => thread::sleep(Duration::from_millis(20)),
            _ => return None,
        }
    }
}

fn hold_gaps(lines: &[DemoLine]) -> BTreeMap<String, f64> {
    let mut presses: BTreeMap<String, u64> = BTreeMap::new();
    let mut gaps = BTreeMap::new();
    for line in lines {
        if line.event != "key" {
            continue;
        }
        let Some(keysym) = line.keysym.clone() else {
            continue;
        };
        if line.phase.as_deref() == Some("press") {
            presses.insert(keysym, line.timestamp_ns);
        } else if let Some(start) = presses.remove(&keysym) {
            let gap = line.timestamp_ns.saturating_sub(start) as f64 / 1_000_000.0;
            gaps.insert(keysym, gap);
        }
    }
    gaps
}

struct Probe {
    id: u32,
    keys: Vec<(bool, String)>,
    resizes: Vec<(u32, u32)>,
    size: (u32, u32),
    destroyed: bool,
}

fn create_probe(conn: &RustConnection, screen: usize) -> Probe {
    let window = create_client_window(
        conn,
        screen,
        Some(("satuk-demo", "Satuk Demo")),
        None,
        Some((80, 60)),
        true,
    );
    let mask = ChangeWindowAttributesAux::new().event_mask(
        EventMask::KEY_PRESS
            | EventMask::KEY_RELEASE
            | EventMask::PROPERTY_CHANGE
            | EventMask::STRUCTURE_NOTIFY,
    );
    let _ = change_window_attributes(conn, window.id, &mask);
    let utf8 = conn
        .intern_atom(false, b"UTF8_STRING")
        .expect("utf8 atom")
        .reply()
        .expect("utf8 reply")
        .atom;
    let net_name = conn
        .intern_atom(false, b"_NET_WM_NAME")
        .expect("net name atom")
        .reply()
        .expect("net name reply")
        .atom;
    let _ = conn.change_property(
        x11rb::protocol::xproto::PropMode::REPLACE,
        window.id,
        net_name,
        utf8,
        8,
        b"Acceptance".len() as u32,
        b"Acceptance",
    );
    let _ = conn.change_property(
        x11rb::protocol::xproto::PropMode::REPLACE,
        window.id,
        x11rb::protocol::xproto::AtomEnum::WM_NAME,
        x11rb::protocol::xproto::AtomEnum::STRING,
        8,
        b"Acceptance".len() as u32,
        b"Acceptance",
    );
    let _ = conn.flush();
    Probe {
        id: window.id,
        keys: Vec::new(),
        resizes: Vec::new(),
        size: (100, 100),
        destroyed: false,
    }
}

fn drain_probes(
    conn: &RustConnection,
    probes: &mut [&mut Probe],
    mapping: &Mapping,
    protocols: u32,
    delete: u32,
) {
    while let Ok(Some(event)) = conn.poll_for_event() {
        match event {
            XEvent::KeyPress(press) => {
                if let Some(probe) = probes
                    .iter_mut()
                    .find(|probe| u64::from(probe.id) == u64::from(press.event))
                {
                    let shifted = u16::from(press.state) & SHIFT_MASK != 0;
                    let name = mapping
                        .keysym_for_keycode(u32::from(press.detail), shifted)
                        .map(name_for_keysym)
                        .unwrap_or_else(|| format!("keycode-{}", press.detail));
                    probe.keys.push((true, name));
                }
            }
            XEvent::KeyRelease(release) => {
                if let Some(probe) = probes
                    .iter_mut()
                    .find(|probe| u64::from(probe.id) == u64::from(release.event))
                {
                    let shifted = u16::from(release.state) & SHIFT_MASK != 0;
                    let name = mapping
                        .keysym_for_keycode(u32::from(release.detail), shifted)
                        .map(name_for_keysym)
                        .unwrap_or_else(|| format!("keycode-{}", release.detail));
                    probe.keys.push((false, name));
                }
            }
            XEvent::ConfigureNotify(notify) => {
                if let Some(probe) = probes.iter_mut().find(|probe| probe.id == notify.window) {
                    let size = (u32::from(notify.width), u32::from(notify.height));
                    if size != probe.size {
                        probe.size = size;
                        probe.resizes.push(size);
                    }
                }
            }
            XEvent::ClientMessage(message)
                if message.type_ == protocols && message.data.as_data32()[0] == delete =>
            {
                if let Some(probe) = probes.iter_mut().find(|probe| probe.id == message.window) {
                    let _ = conn.destroy_window(probe.id);
                    let _ = conn.flush();
                }
            }
            XEvent::DestroyNotify(destroy) => {
                if let Some(probe) = probes.iter_mut().find(|probe| probe.id == destroy.window) {
                    probe.destroyed = true;
                }
            }
            _ => {}
        }
    }
}

fn fake_key(conn: &RustConnection, root: u32, pressed: bool, keycode: u8) {
    let event_type = if pressed {
        KEY_PRESS_EVENT
    } else {
        KEY_RELEASE_EVENT
    };
    xtest::fake_input(conn, event_type, keycode, 0, root, 0, 0, 0)
        .expect("fake key input")
        .check()
        .expect("fake key check");
}

fn run_plan(conn: &RustConnection, root: u32, mapping: &Mapping, plan: &[Planned]) {
    let shift_code = mapping.resolve(SHIFT_L).expect("shift keycode").0 as u8;
    let mut shift_down = false;
    for event in plan {
        let Some((keycode, needs_shift)) = mapping.resolve(event.keysym) else {
            continue;
        };
        if needs_shift && event.pressed && !shift_down {
            fake_key(conn, root, true, shift_code);
            shift_down = true;
        }
        fake_key(conn, root, event.pressed, keycode as u8);
        if event.keysym == SHIFT_L && !needs_shift {
            shift_down = event.pressed;
        }
        if event.pressed && !event.pause.is_zero() {
            thread::sleep(event.pause);
        }
    }
    if shift_down {
        fake_key(conn, root, false, shift_code);
    }
    let _ = conn.flush();
}

fn assert_counts_clean(counts: Counts, observed: usize, injected: usize) {
    assert_eq!(
        (counts.missing, counts.extra, counts.stuck, counts.duplicate),
        (0, 0, 0, 0),
        "key defects over {injected} injected and {observed} received events: {counts:?}"
    );
}

#[test]
fn demo_acceptance_over_the_ipc_socket() {
    let display = Display::start();
    let (conn, screen) = support::connect(&display);
    let root = conn.setup().roots[screen].root;
    let atoms = intern_atoms(&conn, screen);
    let rt = runtime_dir(&display);
    let socket = namespaced_socket(&rt);
    let mut manager = start_manager(&display, &rt);
    assert!(
        wait_for(|| socket.exists(), TIMEOUT),
        "the ipc socket did not appear"
    );
    let mut client = connect_client(&socket);
    assert!(matches!(
        request(&mut client, Command::Version),
        Body::Version { .. }
    ));

    let protocols = conn
        .intern_atom(false, b"WM_PROTOCOLS")
        .expect("protocols atom")
        .reply()
        .expect("protocols reply")
        .atom;
    let delete = conn
        .intern_atom(false, b"WM_DELETE_WINDOW")
        .expect("delete atom")
        .reply()
        .expect("delete reply")
        .atom;
    let mapping = keyboard_mapping(&conn);

    let (mut probe, mut demo, window_id) = match demo_binary() {
        Some(path) => {
            let demo = spawn_demo(&path, &display, &rt);
            let mapped = wait_map(&demo.log);
            let id = u32::try_from(mapped).expect("demo window id");
            (None, Some(demo), id)
        }
        None => {
            let probe = create_probe(&conn, screen);
            let id = probe.id;
            (Some(probe), None, id)
        }
    };
    if probe.is_some() {
        map(&conn, window_id);
    }
    assert!(
        wait_for(
            || property_u32(&conn, root, atoms.net_active_window) == vec![window_id],
            TIMEOUT
        ),
        "the demo window never became active"
    );
    let tiled = geometry(&conn, window_id);

    let (plan, unsupported) = build_plan(&mapping);
    let expected: Vec<(bool, String)> = plan
        .iter()
        .map(|event| (event.pressed, name_for_keysym(event.keysym)))
        .collect();
    assert!(
        unsupported.iter().all(|found| "ığuşöçİ".contains(*found)),
        "unexpected unresolvable characters: {unsupported:?}"
    );
    run_plan(&conn, root, &mapping, &plan);
    thread::sleep(Duration::from_millis(150));
    if let Some(probe) = probe.as_mut() {
        let mut list = [&mut *probe];
        drain_probes(&conn, &mut list, &mapping, protocols, delete);
    }

    configure_window(
        &conn,
        window_id,
        &ConfigureWindowAux::new()
            .width(RESIZE_WIDTH)
            .height(RESIZE_HEIGHT),
    )
    .expect("tiled resize request");
    let _ = conn.flush();
    thread::sleep(Duration::from_millis(300));
    if let Some(probe) = probe.as_mut() {
        let mut list = [&mut *probe];
        drain_probes(&conn, &mut list, &mapping, protocols, delete);
    }
    assert_eq!(
        geometry(&conn, window_id),
        tiled,
        "a tiled client must keep its tile on a configure request"
    );

    let body = request(
        &mut client,
        Command::Window {
            window: WindowId(u64::from(window_id)),
            op: WindowOp::ToggleFloating,
        },
    );
    assert!(matches!(body, Body::Accepted));
    thread::sleep(Duration::from_millis(200));
    if let Some(probe) = probe.as_mut() {
        let mut list = [&mut *probe];
        drain_probes(&conn, &mut list, &mapping, protocols, delete);
    }
    configure_window(
        &conn,
        window_id,
        &ConfigureWindowAux::new()
            .width(RESIZE_WIDTH)
            .height(RESIZE_HEIGHT),
    )
    .expect("floating resize request");
    let _ = conn.flush();
    let resized = wait_for(
        || {
            let (_, _, width, height) = geometry(&conn, window_id);
            (width, height) == (RESIZE_WIDTH as i32, RESIZE_HEIGHT as i32)
        },
        TIMEOUT,
    );
    assert!(
        resized,
        "the floating demo did not receive its requested size"
    );
    if let Some(probe) = probe.as_mut() {
        let mut list = [&mut *probe];
        drain_probes(&conn, &mut list, &mapping, protocols, delete);
    }

    let body = request(&mut client, Command::Windows);
    let Body::Windows(windows) = body else {
        panic!("windows returned the wrong body");
    };
    assert_eq!(windows.len(), 1, "windows list");
    assert_eq!(windows[0].id, u64::from(window_id));
    assert_eq!(windows[0].title, "Acceptance");
    assert_eq!(windows[0].app, "Satuk Demo");
    assert!(windows[0].floating, "the demo should be floating");
    assert_eq!(
        windows[0].rect.map(|rect| (rect.w, rect.h)),
        Some((RESIZE_WIDTH as i32, RESIZE_HEIGHT as i32))
    );
    let body = request(&mut client, Command::Focus);
    assert_eq!(body, Body::Focus(Some(u64::from(window_id))));
    let body = request(&mut client, Command::Workspaces);
    let Body::Workspaces(list) = body else {
        panic!("workspaces returned the wrong body");
    };
    assert_eq!(list.len(), 4, "workspace count");
    assert!(
        list.iter()
            .find(|found| found.number == 1)
            .expect("ws 1")
            .visible
    );

    let mut subscriber = connect_client(&socket);
    subscriber.subscribe().expect("subscribe");
    assert!(matches!(
        request(
            &mut client,
            Command::Execute {
                action: Action::WorkspaceSelect(2),
            }
        ),
        Body::Accepted
    ));
    let notice = subscriber.next_notice().expect("notice transport");
    let Some(Notice::Effects(effects)) = notice else {
        panic!("the subscriber did not receive effects: {notice:?}");
    };
    assert!(!effects.is_empty(), "broadcast effects");
    let body = request(&mut client, Command::Workspaces);
    let Body::Workspaces(list) = body else {
        panic!("workspaces returned the wrong body");
    };
    assert!(
        list.iter()
            .find(|found| found.number == 2)
            .expect("ws 2")
            .visible
    );
    assert!(
        !list
            .iter()
            .find(|found| found.number == 1)
            .expect("ws 1")
            .visible
    );
    let body = request(&mut client, Command::Windows);
    let Body::Windows(windows) = body else {
        panic!("windows returned the wrong body");
    };
    assert!(
        !windows[0].visible,
        "the demo must be hidden on workspace 2"
    );
    assert!(matches!(
        request(
            &mut client,
            Command::Execute {
                action: Action::WorkspaceSelect(1),
            }
        ),
        Body::Accepted
    ));
    let visible = wait_for(
        || {
            let body = request(&mut client, Command::Windows);
            matches!(&body, Body::Windows(windows) if windows[0].visible)
        },
        TIMEOUT,
    );
    assert!(visible, "the demo did not return with workspace 1");

    let config_dir = rt.join("config").join("satuk-desktop");
    fs::create_dir_all(&config_dir).expect("config directory");
    let config_file = config_dir.join("desktop.toml");
    fs::write(&config_file, "version = \"x\"\n").expect("write broken config");
    let body = request(&mut client, Command::ConfigReload { text: None });
    let Body::Diagnostics(list) = body else {
        panic!("a rejected reload must report diagnostics: {body:?}");
    };
    assert!(!list.is_empty(), "diagnostics for the rejected candidate");
    let body = request(&mut client, Command::Windows);
    let Body::Windows(windows) = body else {
        panic!("windows returned the wrong body");
    };
    assert_eq!(windows.len(), 1, "a rejected candidate changes nothing");
    fs::write(&config_file, "version = 1\n").expect("write valid config");
    assert!(matches!(
        request(&mut client, Command::ConfigReload { text: None }),
        Body::Accepted
    ));
    assert!(matches!(
        request(&mut client, Command::ConfigReset),
        Body::Accepted
    ));
    let body = request(&mut client, Command::Windows);
    let Body::Windows(windows) = body else {
        panic!("windows returned the wrong body");
    };
    assert_eq!(windows.len(), 1, "config reset keeps the clients");

    let body = request(&mut client, Command::Focus);
    assert_eq!(body, Body::Focus(Some(u64::from(window_id))));

    let mut helper = create_probe(&conn, screen);
    map(&conn, helper.id);
    let listed = wait_for(|| client_list(&conn, root, &atoms).len() == 2, TIMEOUT);
    assert!(listed, "the helper window never appeared");
    let body = request(
        &mut client,
        Command::Window {
            window: WindowId(u64::from(helper.id)),
            op: WindowOp::Focus,
        },
    );
    assert!(matches!(body, Body::Accepted));
    let body = request(&mut client, Command::Focus);
    assert_eq!(body, Body::Focus(Some(u64::from(helper.id))));
    assert!(matches!(
        request(
            &mut client,
            Command::Execute {
                action: Action::WindowClose,
            }
        ),
        Body::Accepted
    ));
    {
        let mut list: Vec<&mut Probe> = Vec::new();
        if let Some(probe) = probe.as_mut() {
            list.push(probe);
        }
        list.push(&mut helper);
        drain_probes(&conn, list.as_mut_slice(), &mapping, protocols, delete);
    }
    {
        let deadline = Instant::now() + TIMEOUT;
        while !helper.destroyed && Instant::now() < deadline {
            let mut list: Vec<&mut Probe> = Vec::new();
            if let Some(probe) = probe.as_mut() {
                list.push(probe);
            }
            list.push(&mut helper);
            drain_probes(&conn, list.as_mut_slice(), &mapping, protocols, delete);
            thread::sleep(Duration::from_millis(10));
        }
    }
    assert!(helper.destroyed, "the helper window was never destroyed");
    let remaining = wait_for(
        || {
            let body = request(&mut client, Command::Windows);
            matches!(&body, Body::Windows(windows) if windows.len() == 1)
        },
        TIMEOUT,
    );
    assert!(remaining, "the helper window never left the client list");
    let body = request(&mut client, Command::Windows);
    let Body::Windows(windows) = body else {
        panic!("windows returned the wrong body");
    };
    assert_eq!(windows[0].id, u64::from(window_id));
    let focused = wait_for(
        || {
            let body = request(&mut client, Command::Focus);
            body == Body::Focus(Some(u64::from(window_id)))
        },
        TIMEOUT,
    );
    assert!(focused, "the focus did not return to the demo");

    let (received, resizes) = match demo.as_mut() {
        Some(demo) => {
            let message = ClientMessageEvent::new(
                32,
                window_id,
                protocols,
                ClientMessageData::from([delete, 0, 0, 0, 0]),
            );
            let bytes: [u8; 32] = message.into();
            conn.send_event(false, window_id, EventMask::NO_EVENT, bytes)
                .expect("send delete window")
                .check()
                .expect("send delete window check");
            let _ = conn.flush();
            let code = wait_exit(demo);
            assert_eq!(code, Some(0), "the demo exit code");
            let lines = read_lines(&demo.log);
            assert!(
                lines
                    .iter()
                    .any(|line| line.event == "map" && line.window == Some(u64::from(window_id)))
            );
            let received: Vec<(bool, String)> = lines
                .iter()
                .filter(|line| line.event == "key")
                .map(|line| {
                    (
                        line.phase.as_deref() == Some("press"),
                        line.keysym.clone().expect("keysym"),
                    )
                })
                .collect();
            let resizes: Vec<(u32, u32)> = lines
                .iter()
                .filter(|line| line.event == "resize")
                .map(|line| (line.width.expect("width"), line.height.expect("height")))
                .collect();
            assert_eq!(
                lines
                    .iter()
                    .find(|line| line.event == "close")
                    .and_then(|line| line.reason.clone()),
                Some("delete-window".to_string())
            );
            assert_eq!(
                lines
                    .iter()
                    .find(|line| line.event == "exit")
                    .and_then(|line| line.code),
                Some(0)
            );
            let gaps = hold_gaps(&lines);
            for (keysym, target) in [("f", 4u64), ("g", 16), ("h", 35), ("m", 300)] {
                let gap = gaps.get(keysym).copied().unwrap_or(-1.0);
                assert!(
                    gap + 3.0 >= target as f64 && gap <= target as f64 + 30.0,
                    "the hold gap for {keysym} was {gap} ms, expected about {target} ms, all gaps {gaps:?}"
                );
            }
            (received, resizes)
        }
        None => {
            assert!(matches!(
                request(
                    &mut client,
                    Command::Execute {
                        action: Action::WindowClose,
                    }
                ),
                Body::Accepted
            ));
            let probe = probe.as_mut().expect("probe window");
            let deadline = Instant::now() + TIMEOUT;
            while !probe.destroyed && Instant::now() < deadline {
                let mut list = [&mut *probe];
                drain_probes(&conn, &mut list, &mapping, protocols, delete);
                thread::sleep(Duration::from_millis(10));
            }
            assert!(probe.destroyed, "the probe window was never destroyed");
            (probe.keys.clone(), probe.resizes.clone())
        }
    };
    assert_counts_clean(
        compare_counts(&expected, &received),
        received.len(),
        plan.len(),
    );
    assert_eq!(
        resizes.len(),
        3,
        "expected tile, floating placement and requested resizes: {resizes:?}"
    );
    assert_eq!(
        resizes[0],
        (tiled.2 as u32, tiled.3 as u32),
        "the tile resize"
    );
    assert_eq!(
        resizes[2],
        (RESIZE_WIDTH, RESIZE_HEIGHT),
        "the request resize"
    );

    let emptied = wait_for(
        || {
            let body = request(&mut client, Command::Windows);
            matches!(&body, Body::Windows(windows) if windows.is_empty())
        },
        TIMEOUT,
    );
    assert!(emptied, "the closed demo left the client list");
    let status = manager.terminate();
    let status = status.expect("manager exit status");
    assert_eq!(status.code(), Some(0), "manager exit code");
    assert!(!socket.exists(), "the socket must be removed on shutdown");
    let _ = fs::remove_dir_all(&rt);
}

#[test]
fn busy_socket_keeps_the_session_alive() {
    let display = Display::start();
    let (conn, screen) = support::connect(&display);
    let root = conn.setup().roots[screen].root;
    let atoms = intern_atoms(&conn, screen);
    let rt = runtime_dir(&display);
    let socket = derived_socket(&rt, &display);
    fs::create_dir_all(socket.parent().expect("socket parent")).expect("socket directory");
    let holder = UnixListener::bind(&socket).expect("hold the socket path");
    let mut manager = Manager::start_with(
        &display,
        None,
        &[("XDG_RUNTIME_DIR", rt.to_str().expect("runtime dir path"))],
    );
    assert!(
        wait_for(
            || !property_u32(&conn, root, atoms.net_supporting_wm_check).is_empty(),
            TIMEOUT
        ),
        "the manager did not start"
    );
    let output = manager.drain_output(Duration::from_secs(2));
    assert!(
        output.contains("already serves another session"),
        "the busy diagnostic is missing: {output}"
    );
    let window = create_client_window(&conn, screen, None, None, None, true);
    map(&conn, window.id);
    assert!(
        wait_for(|| client_list(&conn, root, &atoms).len() == 1, TIMEOUT),
        "the manager stopped managing windows after a busy socket"
    );
    let status = manager.terminate();
    let status = status.expect("manager exit status");
    assert_eq!(status.code(), Some(0), "manager exit code");
    assert!(socket.exists(), "the busy holder socket must stay in place");
    drop(holder);
    let _ = fs::remove_dir_all(&rt);
}
