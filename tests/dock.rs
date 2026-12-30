mod support;

use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};
use satuk::geometry::Edges;
use satuk::ipc::{self, Client};
use satuk::protocol::{Body, Command, Reply};
use satukx11::atoms::Atoms;
use support::{
    Display, Manager, TIMEOUT, client_list, create_client_window, geometry, intern_atoms, map,
    property_u32, set_strut, set_window_type, wait_client_list, wait_for, wait_geometry,
};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{
    AtomEnum, ConfigureWindowAux, ConnectionExt, configure_window, delete_property,
};
use x11rb::rust_connection::RustConnection;

#[test]
fn a_dock_type_arriving_after_map_adopts_the_window_and_reserves_its_struts() {
    let display = Display::start();
    let (conn, screen) = support::connect(&display);
    let root = conn.setup().roots[screen].root;
    let atoms = intern_atoms(&conn, screen);
    let mut manager = Manager::start(&display, None);

    let first = create_client_window(
        &conn,
        screen,
        Some(("first", "SatukTest")),
        None,
        None,
        false,
    );
    let second = create_client_window(
        &conn,
        screen,
        Some(("second", "SatukTest")),
        None,
        None,
        false,
    );
    map(&conn, first.id);
    map(&conn, second.id);
    wait_client_list(&conn, root, &atoms, 2);

    let panel = create_client_window(
        &conn,
        screen,
        Some(("panel", "SatukPanel")),
        None,
        None,
        false,
    );
    map(&conn, panel.id);
    let listed = wait_client_list(&conn, root, &atoms, 3);
    assert!(
        listed.contains(&panel.id),
        "the panel window was never managed as a client"
    );
    assert!(
        wait_for(
            || property_u32(&conn, root, atoms.net_active_window) == vec![panel.id],
            TIMEOUT
        ),
        "the panel window did not hold focus while it was a plain client"
    );

    set_window_type(&conn, panel.id, "_NET_WM_WINDOW_TYPE_DOCK");
    let released = wait_for(
        || !client_list(&conn, root, &atoms).contains(&panel.id),
        TIMEOUT,
    );
    assert!(
        released,
        "the panel stayed in the client list after the dock type arrived"
    );
    assert_eq!(
        client_list(&conn, root, &atoms),
        vec![first.id, second.id],
        "the adopted dock reshaped the client list"
    );
    let refocused = wait_for(
        || property_u32(&conn, root, atoms.net_active_window) == vec![second.id],
        TIMEOUT,
    );
    assert!(
        refocused,
        "focus did not move to the previous candidate when the focused client became a dock"
    );

    set_strut(&conn, panel.id, 0, 0, 40, 0);
    let reserved = wait_for(
        || property_u32(&conn, root, atoms.net_work_area) == vec![0, 40, 1366, 728],
        TIMEOUT,
    );
    assert!(
        reserved,
        "the strut of the late dock did not shrink the work area"
    );
    assert!(
        wait_geometry(&conn, first.id, (0, 40, 683, 728)),
        "the master did not tile into the reserved work area: {:?}",
        geometry(&conn, first.id)
    );
    assert!(
        wait_geometry(&conn, second.id, (683, 40, 683, 728)),
        "the stack did not tile into the reserved work area: {:?}",
        geometry(&conn, second.id)
    );

    let docked = geometry(&conn, panel.id);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(
        geometry(&conn, panel.id),
        docked,
        "the manager reconfigured the adopted dock"
    );
    configure_window(
        &conn,
        panel.id,
        &ConfigureWindowAux::new().x(0).y(0).width(1366).height(40),
    )
    .expect("dock configure request");
    let _ = conn.flush();
    assert!(
        wait_geometry(&conn, panel.id, (0, 0, 1366, 40)),
        "the dock could not size itself after adoption: {:?}",
        geometry(&conn, panel.id)
    );

    conn.destroy_window(panel.id).expect("destroy the dock");
    let _ = conn.flush();
    let reverted = wait_for(
        || property_u32(&conn, root, atoms.net_work_area) == vec![0, 0, 1366, 768],
        TIMEOUT,
    );
    assert!(
        reverted,
        "the work area did not revert after the dock went away: {:?}",
        property_u32(&conn, root, atoms.net_work_area)
    );
    assert!(
        wait_geometry(&conn, first.id, (0, 0, 683, 768)),
        "the master did not reclaim the reserved area: {:?}",
        geometry(&conn, first.id)
    );
    assert!(
        wait_geometry(&conn, second.id, (683, 0, 683, 768)),
        "the stack did not reclaim the reserved area: {:?}",
        geometry(&conn, second.id)
    );

    let status = manager.terminate();
    assert_eq!(status.and_then(|status| status.code()), Some(0));
}

#[test]
fn a_dock_that_loses_the_type_becomes_a_managed_client_again() {
    let display = Display::start();
    let (conn, screen) = support::connect(&display);
    let root = conn.setup().roots[screen].root;
    let atoms = intern_atoms(&conn, screen);
    let mut manager = Manager::start(&display, None);

    let first = create_client_window(
        &conn,
        screen,
        Some(("first", "SatukTest")),
        None,
        None,
        false,
    );
    map(&conn, first.id);
    wait_client_list(&conn, root, &atoms, 1);

    let panel = create_client_window(
        &conn,
        screen,
        Some(("panel", "SatukPanel")),
        None,
        None,
        false,
    );
    set_window_type(&conn, panel.id, "_NET_WM_WINDOW_TYPE_DOCK");
    set_strut(&conn, panel.id, 0, 0, 40, 0);
    map(&conn, panel.id);
    let reserved = wait_for(
        || property_u32(&conn, root, atoms.net_work_area) == vec![0, 40, 1366, 728],
        TIMEOUT,
    );
    assert!(reserved, "the dock did not reserve its strut at map time");
    assert_eq!(
        client_list(&conn, root, &atoms),
        vec![first.id],
        "the dock became a client at map time"
    );

    delete_property(&conn, panel.id, atoms.net_wm_window_type).expect("delete the window type");
    let _ = conn.flush();
    let promoted = wait_for(
        || client_list(&conn, root, &atoms).contains(&panel.id),
        TIMEOUT,
    );
    assert!(
        promoted,
        "the dock was not managed again after losing the type"
    );
    assert_eq!(
        property_u32(&conn, root, atoms.net_work_area),
        vec![0, 0, 1366, 768],
        "the strut reservation outlived the dock type"
    );
    assert!(
        wait_geometry(&conn, first.id, (0, 0, 683, 768)),
        "the master did not reclaim the reserved area: {:?}",
        geometry(&conn, first.id)
    );
    assert!(
        wait_geometry(&conn, panel.id, (683, 0, 683, 768)),
        "the promoted window is not tiled: {:?}",
        geometry(&conn, panel.id)
    );
    assert_eq!(
        property_u32(&conn, panel.id, atoms.wm_state)
            .first()
            .copied(),
        Some(1),
        "the promoted window has no normal WM_STATE"
    );

    let status = manager.terminate();
    assert_eq!(status.and_then(|status| status.code()), Some(0));
}

fn shell_binaries() -> Option<(PathBuf, PathBuf, Option<PathBuf>)> {
    let session = PathBuf::from(std::env::var_os("SATUK_SESSION_BIN")?);
    let shell = PathBuf::from(std::env::var_os("SATUK_SHELL_BIN")?);
    if !session.is_file() || !shell.is_file() {
        return None;
    }
    let lib = std::env::var_os("SATUK_SHELL_LIB")
        .map(PathBuf::from)
        .filter(|path| path.is_dir());
    Some((session, shell, lib))
}

fn demo_binary() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("SATUK_DEMO_BIN")?);
    path.is_file().then_some(path)
}

fn runtime_dir(display: &Display) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "satuk-x11-shell-{}-{}",
        std::process::id(),
        display.number
    ));
    std::fs::create_dir_all(&path).expect("runtime dir");
    path
}

fn connect_client(socket: &Path) -> Client {
    let started = Instant::now();
    loop {
        match Client::connect(socket) {
            Ok(client) => return client,
            Err(_) if started.elapsed() < TIMEOUT => thread::sleep(Duration::from_millis(20)),
            Err(error) => panic!("connect to the session socket: {error}"),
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

fn window_text(conn: &RustConnection, window: u32, property: u32, encoding: u32) -> Option<String> {
    let reply = conn
        .get_property(false, window, property, encoding, 0, 1024)
        .ok()?
        .reply()
        .ok()?;
    if reply.type_ == 0 || reply.value.is_empty() {
        return None;
    }
    let text = String::from_utf8_lossy(&reply.value).to_string();
    Some(text.split('\u{0}').next().unwrap_or("").to_string())
}

fn panel_window(conn: &RustConnection, root: u32, atoms: &Atoms) -> Option<u32> {
    let tree = conn.query_tree(root).ok()?.reply().ok()?;
    for window in tree.children {
        let title = window_text(conn, window, atoms.net_wm_name, atoms.utf8_string).or_else(|| {
            window_text(
                conn,
                window,
                AtomEnum::WM_NAME.into(),
                AtomEnum::STRING.into(),
            )
        });
        if title.as_deref() == Some("satuk-shell-panel") {
            return Some(window);
        }
    }
    None
}

struct Session {
    child: Child,
    log: PathBuf,
}

impl Session {
    fn terminate(&mut self) -> Option<ExitStatus> {
        if let Some(pid) = Pid::from_raw(i32::try_from(self.child.id()).unwrap_or(0)) {
            let _ = kill_process(pid, Signal::TERM);
        }
        let started = Instant::now();
        while started.elapsed() < TIMEOUT {
            match self.child.try_wait() {
                Ok(Some(status)) => return Some(status),
                Ok(None) => thread::sleep(Duration::from_millis(10)),
                Err(_) => break,
            }
        }
        let _ = self.child.kill();
        self.child.wait().ok()
    }

    fn log_text(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Demo {
    child: Child,
}

impl Drop for Demo {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_demo(binary: &Path, display: &Display) -> Demo {
    let child = std::process::Command::new(binary)
        .args(["x11", "--title", "Dock Gate", "--seconds", "90"])
        .env("DISPLAY", display.name())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn satuk-demo");
    Demo { child }
}

#[test]
fn the_real_shell_panel_is_adopted_as_a_dock() {
    let Some((session_bin, shell_bin, lib_dir)) = shell_binaries() else {
        return;
    };
    let display = Display::start();
    let (conn, screen) = support::connect(&display);
    let root = conn.setup().roots[screen].root;
    let atoms = intern_atoms(&conn, screen);
    let rt = runtime_dir(&display);
    std::fs::create_dir_all(rt.join("config")).expect("config directory");
    let log = rt.join("session.log");

    let mut command = std::process::Command::new(&session_bin);
    command
        .args(["x11", "--ready-timeout-ms", "20000"])
        .env("DISPLAY", display.name())
        .env("XDG_RUNTIME_DIR", &rt)
        .env("XDG_CONFIG_HOME", rt.join("config"))
        .env("SATUK_SESSION_WM", env!("CARGO_BIN_EXE_satuk-x11"))
        .env("SATUK_SESSION_SHELL", &shell_bin)
        .env("SATUK_SHELL_X11_LIB_DIR", "")
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&log).expect("session log file"));
    if let Some(lib) = &lib_dir {
        command.env("LD_LIBRARY_PATH", lib);
    }
    let child = command.spawn().expect("spawn satuk-session");
    let socket = ipc::socket_path(|name| match name {
        "XDG_RUNTIME_DIR" => Some(rt.display().to_string()),
        "SATUK_NAMESPACE" => Some(format!("session-{}", child.id())),
        _ => None,
    })
    .expect("session socket path");
    let mut session = Session { child, log };

    let bound = wait_for(|| socket.exists(), TIMEOUT);
    assert!(
        bound,
        "the session socket never appeared: {}",
        session.log_text()
    );
    let mut client = connect_client(&socket);

    let found = wait_for(|| panel_window(&conn, root, &atoms).is_some(), TIMEOUT);
    assert!(
        found,
        "the shell panel window never appeared: {}",
        session.log_text()
    );
    let panel = panel_window(&conn, root, &atoms).expect("panel window id");
    let typed = wait_for(
        || {
            property_u32(&conn, panel, atoms.net_wm_window_type)
                == vec![atoms.net_wm_window_type_dock]
        },
        TIMEOUT,
    );
    assert!(
        typed,
        "the panel window does not carry the dock type: {:?}",
        property_u32(&conn, panel, atoms.net_wm_window_type)
    );
    let excluded = wait_for(
        || !client_list(&conn, root, &atoms).contains(&panel),
        TIMEOUT,
    );
    assert!(
        excluded,
        "the panel stayed in the client list: {:?}",
        client_list(&conn, root, &atoms)
    );
    let reserved = wait_for(
        || property_u32(&conn, root, atoms.net_work_area) == vec![0, 32, 1366, 736],
        TIMEOUT,
    );
    assert!(
        reserved,
        "the work area does not reflect the 32 pixel panel reservation: {:?}",
        property_u32(&conn, root, atoms.net_work_area)
    );
    let body = request(&mut client, Command::Outputs);
    let Body::Outputs(outputs) = body else {
        panic!("outputs returned the wrong body");
    };
    assert_eq!(outputs.len(), 1, "output count");
    assert_eq!(
        outputs[0].reserved,
        Edges::new(32, 0, 0, 0),
        "the reserved edges of the only output"
    );

    let master = create_client_window(
        &conn,
        screen,
        Some(("probe", "SatukProbe")),
        None,
        None,
        false,
    );
    let stack = create_client_window(
        &conn,
        screen,
        Some(("probe", "SatukProbe")),
        None,
        None,
        false,
    );
    map(&conn, master.id);
    map(&conn, stack.id);
    assert!(
        wait_geometry(&conn, master.id, (0, 32, 683, 736)),
        "the master tile ignored the panel: {:?}",
        geometry(&conn, master.id)
    );
    assert!(
        wait_geometry(&conn, stack.id, (683, 32, 683, 736)),
        "the stack tile ignored the panel: {:?}",
        geometry(&conn, stack.id)
    );

    let mut demo = demo_binary().map(|binary| spawn_demo(&binary, &display));
    if let Some(demo) = demo.as_mut() {
        let _ = demo;
        let joined = wait_for(
            || {
                let body = request(&mut client, Command::Windows);
                matches!(&body, Body::Windows(windows) if windows.iter().any(|found| found.instance == "satuk-demo"))
            },
            TIMEOUT,
        );
        assert!(joined, "the demo client never joined the session");
        let body = request(&mut client, Command::Windows);
        let Body::Windows(windows) = body else {
            panic!("windows returned the wrong body");
        };
        let info = windows
            .iter()
            .find(|found| found.instance == "satuk-demo")
            .expect("demo window info");
        let rect = info.rect.expect("demo window rect");
        assert!(
            rect.y >= 32,
            "the demo window tiles under the panel: {rect:?}"
        );
        assert!(
            rect.y + rect.h <= 768,
            "the demo window leaves the work area: {rect:?}"
        );
    }

    let clean = wait_for(
        || {
            let body = request(&mut client, Command::Windows);
            matches!(&body, Body::Windows(windows) if windows.iter().all(|found| found.title != "satuk-shell-panel" && found.instance != "satuk-shell"))
        },
        TIMEOUT,
    );
    assert!(
        clean,
        "the shell panel leaked into the IPC window list: {:?}",
        {
            let body = request(&mut client, Command::Windows);
            let Body::Windows(windows) = body else {
                panic!("windows returned the wrong body");
            };
            windows
        }
    );
    assert_ne!(
        property_u32(&conn, root, atoms.net_active_window),
        vec![panel],
        "the adopted panel took focus"
    );

    let status = session.terminate();
    let status = status.expect("session exit status");
    assert_eq!(status.code(), Some(0), "session exit code");
    assert!(!socket.exists(), "the socket must be removed on shutdown");
    let _ = std::fs::remove_dir_all(&rt);
}
