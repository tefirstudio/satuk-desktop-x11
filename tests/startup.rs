mod support;

use std::time::Duration;
use support::{Display, Manager, TIMEOUT, property_u32, selection_owner, wait_for};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::ConnectionExt as _;

#[test]
fn startup_owns_the_selection_and_releases_it_on_sigterm() {
    let display = Display::start();
    let (conn, screen) = support::connect(&display);
    let root = conn.setup().roots[screen].root;
    let atoms = support::intern_atoms(&conn, screen);
    let check_atom = atoms.net_supporting_wm_check;
    let name_atom = atoms.net_wm_name;
    let wm_s = atoms.wm_s;

    let mut manager = Manager::start(&display, None);
    let appeared = wait_for(
        || {
            let check = property_u32(&conn, root, check_atom);
            !check.is_empty() && selection_owner(&conn, wm_s) == check[0]
        },
        TIMEOUT,
    );
    assert!(appeared, "the supporting wm check property did not appear");
    let check = property_u32(&conn, root, check_atom)[0];
    let children = conn.query_tree(root).unwrap().reply().unwrap().children;
    assert!(
        children.contains(&check),
        "the check window is not a child of the root window"
    );
    let name = conn
        .get_property(false, check, name_atom, 0u32, 0, 64)
        .unwrap()
        .reply()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&name.value), "satuk-x11");

    let mut second = Manager::start(&display, None);
    let status = second.exit_status();
    let status = status.expect("the second instance did not exit");
    assert_eq!(status.code(), Some(3), "the second instance exit code");
    let output = second.drain_output(TIMEOUT);
    assert!(
        output.contains("Another window manager is running"),
        "the english error message is missing: {output}"
    );

    let mut localized = Manager::start(&display, Some("tr_TR.UTF-8"));
    let status = localized.exit_status();
    let status = status.expect("the localized instance did not exit");
    assert_eq!(status.code(), Some(3), "the localized instance exit code");
    let output = localized.drain_output(TIMEOUT);
    assert!(
        output.contains("pencere yöneticisi"),
        "the turkish error message is missing: {output}"
    );

    let status = manager.terminate();
    let status = status.expect("the manager did not stop on SIGTERM");
    assert_eq!(status.code(), Some(0), "the manager exit code");
    assert_eq!(
        selection_owner(&conn, wm_s),
        0,
        "the selection is still owned"
    );
    let restored = wait_for(|| property_u32(&conn, root, check_atom).is_empty(), TIMEOUT);
    assert!(restored, "the root properties were not restored");
    let _ = manager.drain_output(Duration::from_secs(1));
}
