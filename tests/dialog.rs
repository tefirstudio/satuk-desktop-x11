mod support;

use x11rb::connection::Connection as _;

use support::{
    Display, Manager, create_client_window, intern_atoms, map, property_u32, wait_client_list,
    wait_geometry,
};

const FLOATED: (i32, i32, i32, i32) = (273, 154, 819, 460);

#[test]
fn transient_dialog_floats_in_the_hybrid_layout() {
    let display = Display::start();
    let (conn, screen) = support::connect(&display);
    let root = conn.setup().roots[screen].root;
    let atoms = intern_atoms(&conn, screen);
    let mut manager = Manager::start(&display, None);

    let owner = create_client_window(
        &conn,
        screen,
        Some(("owner", "SatukTest")),
        None,
        None,
        false,
    );
    map(&conn, owner.id);
    let dialog = create_client_window(
        &conn,
        screen,
        Some(("dialog", "SatukTest")),
        Some(owner.id),
        None,
        false,
    );
    map(&conn, dialog.id);

    let list = wait_client_list(&conn, root, &atoms, 2);
    assert_eq!(list, vec![owner.id, dialog.id]);

    assert!(
        wait_geometry(&conn, dialog.id, FLOATED),
        "the dialog did not float centered: {:?}",
        support::geometry(&conn, dialog.id)
    );
    let active = property_u32(&conn, root, atoms.net_active_window);
    assert_eq!(active, vec![dialog.id], "the dialog is not focused");

    let status = manager.terminate();
    assert_eq!(status.and_then(|status| status.code()), Some(0));
}
