mod support;

use x11rb::connection::Connection as _;

use support::{
    Display, Manager, TIMEOUT, client_list, create_client_window, enumerate_outputs, intern_atoms,
    map, property_u32, set_strut, wait_client_list, wait_for, wait_geometry,
};

const MASTER: (i32, i32, i32, i32) = (0, 0, 683, 768);
const STACK: (i32, i32, i32, i32) = (683, 0, 683, 768);
const MASTER_WITH_DOCK: (i32, i32, i32, i32) = (0, 40, 683, 728);
const STACK_WITH_DOCK: (i32, i32, i32, i32) = (683, 40, 683, 728);

#[test]
fn outputs_are_enumerated_and_geometry_changes_relayout_clients() {
    let display = Display::start();
    let (conn, screen) = support::connect(&display);
    let root = conn.setup().roots[screen].root;
    let atoms = intern_atoms(&conn, screen);
    let mut manager = Manager::start(&display, None);

    let work_area_atom = x11rb::protocol::xproto::intern_atom(&conn, false, b"_NET_WORKAREA")
        .expect("workarea atom")
        .reply()
        .expect("workarea reply")
        .atom;
    let initial = wait_for(
        || property_u32(&conn, root, work_area_atom) == vec![0, 0, 1366, 768],
        TIMEOUT,
    );
    assert!(
        initial,
        "the work area property is missing at startup: {:?}",
        property_u32(&conn, root, work_area_atom)
    );

    let outputs = enumerate_outputs(&conn, root);
    assert!(
        !outputs.is_empty(),
        "the RandR enumeration found no connected output"
    );
    let (_, x, y, width, height) = outputs[0];
    assert_eq!((x, y, width, height), (0, 0, 1366, 768));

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
    assert!(wait_geometry(&conn, first.id, MASTER));
    assert!(wait_geometry(&conn, second.id, STACK));

    let dock = create_client_window(
        &conn,
        screen,
        Some(("dock", "SatukPanel")),
        None,
        None,
        false,
    );
    support::set_window_type(&conn, dock.id, "_NET_WM_WINDOW_TYPE_DOCK");
    set_strut(&conn, dock.id, 0, 0, 40, 0);
    map(&conn, dock.id);
    let reserved = wait_for(
        || property_u32(&conn, root, work_area_atom) == vec![0, 40, 1366, 728],
        TIMEOUT,
    );
    assert!(reserved, "the work area did not shrink for the dock strut");
    assert!(
        wait_geometry(&conn, first.id, MASTER_WITH_DOCK),
        "the master did not relayout: {:?}",
        support::geometry(&conn, first.id)
    );
    assert!(
        wait_geometry(&conn, second.id, STACK_WITH_DOCK),
        "the stack did not relayout: {:?}",
        support::geometry(&conn, second.id)
    );
    let list = client_list(&conn, root, &atoms);
    assert_eq!(list, vec![first.id, second.id], "the dock became a client");

    let status = manager.terminate();
    assert_eq!(status.and_then(|status| status.code()), Some(0));
}
