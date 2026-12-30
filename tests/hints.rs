mod support;

use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::ConnectionExt as _;

use support::{
    Display, HEIGHT, Manager, TIMEOUT, WIDTH, create_client_window, geometry, intern_atoms, map,
    property_u32, wait_client_list, wait_for,
};

fn inside_work_area(rect: (i32, i32, i32, i32)) -> bool {
    rect.0 >= 0 && rect.1 >= 0 && rect.0 + rect.2 <= WIDTH && rect.1 + rect.3 <= HEIGHT
}

#[test]
fn oversized_minimum_hints_never_leave_the_work_area() {
    let display = Display::start();
    let (conn, screen) = support::connect(&display);
    let root = conn.setup().roots[screen].root;
    let atoms = intern_atoms(&conn, screen);
    let mut manager = Manager::start(&display, None);

    let huge = create_client_window(
        &conn,
        screen,
        Some(("huge", "SatukTest")),
        None,
        Some((3000, 2000)),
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
    map(&conn, huge.id);
    map(&conn, second.id);
    let list = wait_client_list(&conn, root, &atoms, 2);

    let settled = wait_for(
        || {
            inside_work_area(geometry(&conn, huge.id))
                && inside_work_area(geometry(&conn, second.id))
        },
        TIMEOUT,
    );
    assert!(settled, "the tiled geometries left the work area");
    assert!(list.contains(&huge.id) && list.contains(&second.id));

    let dialog = create_client_window(
        &conn,
        screen,
        Some(("dialog", "SatukTest")),
        Some(second.id),
        Some((3000, 2000)),
        false,
    );
    map(&conn, dialog.id);
    wait_client_list(&conn, root, &atoms, 3);
    let settled = wait_for(|| inside_work_area(geometry(&conn, dialog.id)), TIMEOUT);
    assert!(settled, "the floating dialog left the work area");

    let before = geometry(&conn, second.id);
    let _ = conn.configure_window(
        second.id,
        &x11rb::protocol::xproto::ConfigureWindowAux::new()
            .x(2000)
            .y(1500)
            .width(3000)
            .height(2500),
    );
    let _ = conn.flush();
    let deadline = Instant::now() + TIMEOUT;
    let mut notified = false;
    while Instant::now() < deadline {
        match conn.poll_for_event() {
            Ok(Some(x11rb::protocol::Event::ConfigureNotify(notify))) => {
                if notify.window == second.id {
                    notified = true;
                    break;
                }
            }
            Ok(Some(_)) => {}
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => break,
        }
    }
    assert!(
        notified,
        "the tiled client received no synthetic configure notify"
    );
    assert_eq!(
        geometry(&conn, second.id),
        before,
        "the tiled client accepted a configure request"
    );

    let status = manager.terminate();
    assert_eq!(status.and_then(|status| status.code()), Some(0));
    let _ = property_u32(&conn, root, atoms.net_client_list);
}
