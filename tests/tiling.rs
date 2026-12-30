mod support;

use x11rb::connection::Connection as _;

use support::{
    Display, Manager, create_client_window, intern_atoms, map, property_u32, wait_client_list,
    wait_geometry,
};

const MASTER: (i32, i32, i32, i32) = (0, 0, 683, 768);
const STACK: (i32, i32, i32, i32) = (683, 0, 683, 768);

#[test]
fn two_clients_tile_into_master_and_stack() {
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

    let list = wait_client_list(&conn, root, &atoms, 2);
    assert_eq!(list, vec![first.id, second.id]);

    assert!(
        wait_geometry(&conn, first.id, MASTER),
        "the first client is not the master half: {:?}",
        support::geometry(&conn, first.id)
    );
    assert!(
        wait_geometry(&conn, second.id, STACK),
        "the second client is not the stack half: {:?}",
        support::geometry(&conn, second.id)
    );

    let active = property_u32(&conn, root, atoms.net_active_window);
    assert_eq!(active, vec![second.id], "the second client is not active");

    assert_eq!(
        property_u32(&conn, first.id, atoms.net_frame_extents),
        vec![0, 0, 0, 0],
        "the frame extents are not zero"
    );
    let state = property_u32(&conn, first.id, atoms.wm_state);
    assert_eq!(
        state.first().copied(),
        Some(1),
        "the wm state is not normal"
    );
    let allowed = property_u32(&conn, second.id, atoms.net_wm_allowed_actions);
    assert!(
        allowed.contains(&atoms.net_wm_action_close),
        "the close action is not allowed"
    );

    let status = manager.terminate();
    assert_eq!(status.and_then(|status| status.code()), Some(0));
}
