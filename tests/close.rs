mod support;

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::ConnectionExt as _;

use support::{
    Display, Manager, TIMEOUT, create_client_window, intern_atoms, map, property_u32,
    send_root_message, wait_client_list, wait_client_message, wait_for,
};

#[test]
fn close_window_message_closes_the_client_and_restores_focus() {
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
        true,
    );
    let second = create_client_window(
        &conn,
        screen,
        Some(("second", "SatukTest")),
        None,
        None,
        true,
    );
    map(&conn, first.id);
    map(&conn, second.id);
    wait_client_list(&conn, root, &atoms, 2);

    send_root_message(
        &conn,
        root,
        second.id,
        atoms.net_close_window,
        [2, 0, 0, 0, 0],
    );
    let message = wait_client_message(&conn, second.id, atoms.wm_protocols)
        .expect("the client did not receive the delete window protocol");
    assert_eq!(message[0], atoms.wm_delete_window);

    conn.destroy_window(second.id).unwrap();
    let list = wait_client_list(&conn, root, &atoms, 1);
    assert_eq!(list, vec![first.id], "the client list did not shrink");
    let focused = wait_for(
        || property_u32(&conn, root, atoms.net_active_window) == vec![first.id],
        TIMEOUT,
    );
    assert!(focused, "the focus did not return to the first client");

    let status = manager.terminate();
    assert_eq!(status.and_then(|status| status.code()), Some(0));
}
