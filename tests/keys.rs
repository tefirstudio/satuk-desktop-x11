mod support;

use x11rb::connection::Connection as _;

use support::{
    Display, KEYSYM_LEFT, KEYSYM_ONE, KEYSYM_SHIFT_L, KEYSYM_SPACE, KEYSYM_SUPER_L, KEYSYM_TWO,
    KeySender, Manager, TIMEOUT, create_client_window, intern_atoms, is_mapped, map, property_u32,
    wait_client_list, wait_for, wait_geometry,
};

const MASTER: (i32, i32, i32, i32) = (0, 0, 683, 768);
const STACK: (i32, i32, i32, i32) = (683, 0, 683, 768);
const FLOATED: (i32, i32, i32, i32) = (273, 154, 819, 460);

#[test]
fn chords_float_focus_and_switch_workspaces() {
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
    assert!(wait_geometry(&conn, first.id, MASTER));
    assert!(wait_geometry(&conn, second.id, STACK));

    let (sender_conn, sender_screen) = support::connect(&display);
    let sender_root = sender_conn.setup().roots[sender_screen].root;
    let sender = KeySender::new(sender_conn, sender_root);
    let toggle = [KEYSYM_SUPER_L, KEYSYM_SHIFT_L, KEYSYM_SPACE];

    sender.press_release(&toggle);
    assert!(
        wait_geometry(&conn, second.id, FLOATED),
        "the floating geometry is wrong: {:?}",
        support::geometry(&conn, second.id)
    );
    sender.press_release(&toggle);
    assert!(
        wait_geometry(&conn, second.id, STACK),
        "the tiled geometry did not come back: {:?}",
        support::geometry(&conn, second.id)
    );

    sender.press_release(&[KEYSYM_SUPER_L, KEYSYM_LEFT]);
    let focused = wait_for(
        || property_u32(&conn, root, atoms.net_active_window) == vec![first.id],
        TIMEOUT,
    );
    assert!(focused, "the focus did not move to the first client");

    sender.press_release(&[KEYSYM_SUPER_L, KEYSYM_TWO]);
    let switched = wait_for(
        || property_u32(&conn, root, atoms.net_current_desktop) == vec![1],
        TIMEOUT,
    );
    assert!(switched, "the second workspace is not active");
    let hidden = wait_for(
        || !is_mapped(&conn, first.id) && !is_mapped(&conn, second.id),
        TIMEOUT,
    );
    assert!(hidden, "the clients of the first workspace stayed mapped");

    sender.press_release(&[KEYSYM_SUPER_L, KEYSYM_ONE]);
    let back = wait_for(
        || property_u32(&conn, root, atoms.net_current_desktop) == vec![0],
        TIMEOUT,
    );
    assert!(back, "the first workspace is not active again");
    let shown = wait_for(
        || is_mapped(&conn, first.id) && is_mapped(&conn, second.id),
        TIMEOUT,
    );
    assert!(shown, "the clients did not come back");
    let remembered = wait_for(
        || property_u32(&conn, root, atoms.net_active_window) == vec![first.id],
        TIMEOUT,
    );
    assert!(remembered, "the remembered focus was lost");

    let status = manager.terminate();
    assert_eq!(status.and_then(|status| status.code()), Some(0));
}
