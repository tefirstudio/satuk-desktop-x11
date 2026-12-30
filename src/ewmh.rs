use satuk::window::Flags;
use x11rb::protocol::xproto::{Atom, PropMode, Window, change_property, delete_property};
use x11rb::rust_connection::RustConnection;

use crate::atoms::Atoms;

pub const WITHDRAWN_STATE: u32 = 0;
pub const NORMAL_STATE: u32 = 1;
pub const ICONIC_STATE: u32 = 3;

fn cardinals(conn: &RustConnection, window: Window, property: Atom, values: &[u32]) {
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for value in values {
        bytes.extend_from_slice(&value.to_ne_bytes());
    }
    let _ = change_property(
        conn,
        PropMode::REPLACE,
        window,
        property,
        x11rb::protocol::xproto::AtomEnum::CARDINAL,
        32,
        values.len() as u32,
        &bytes,
    );
}

fn windows(conn: &RustConnection, window: Window, property: Atom, values: &[Window]) {
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for value in values {
        bytes.extend_from_slice(&value.to_ne_bytes());
    }
    let _ = change_property(
        conn,
        PropMode::REPLACE,
        window,
        property,
        x11rb::protocol::xproto::AtomEnum::WINDOW,
        32,
        values.len() as u32,
        &bytes,
    );
}

fn atom_list(conn: &RustConnection, window: Window, property: Atom, values: &[Atom]) {
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for value in values {
        bytes.extend_from_slice(&value.to_ne_bytes());
    }
    let _ = change_property(
        conn,
        PropMode::REPLACE,
        window,
        property,
        x11rb::protocol::xproto::AtomEnum::ATOM,
        32,
        values.len() as u32,
        &bytes,
    );
}

pub fn set_utf8(conn: &RustConnection, window: Window, property: Atom, utf8: &str, type_: Atom) {
    let _ = change_property(
        conn,
        PropMode::REPLACE,
        window,
        property,
        type_,
        8,
        utf8.len() as u32,
        utf8.as_bytes(),
    );
}

pub fn delete(conn: &RustConnection, window: Window, property: Atom) {
    let _ = delete_property(conn, window, property);
}

pub fn install_check_window_properties(
    conn: &RustConnection,
    atoms: &Atoms,
    root: Window,
    check: Window,
) {
    windows(conn, root, atoms.net_supporting_wm_check, &[check]);
    windows(conn, check, atoms.net_supporting_wm_check, &[check]);
    set_utf8(
        conn,
        check,
        atoms.net_wm_name,
        crate::info::name(),
        atoms.utf8_string,
    );
    atom_list(conn, root, atoms.net_supported, &atoms.supported());
}

pub fn install_client_properties(conn: &RustConnection, atoms: &Atoms, window: Window) {
    cardinals(conn, window, atoms.wm_state, &[NORMAL_STATE, 0]);
    atom_list(conn, window, atoms.net_wm_state, &[]);
    cardinals(conn, window, atoms.net_frame_extents, &[0, 0, 0, 0]);
    atom_list(
        conn,
        window,
        atoms.net_wm_allowed_actions,
        &[
            atoms.net_wm_action_move,
            atoms.net_wm_action_resize,
            atoms.net_wm_action_minimize,
            atoms.net_wm_action_fullscreen,
            atoms.net_wm_action_maximize_horz,
            atoms.net_wm_action_maximize_vert,
            atoms.net_wm_action_close,
            atoms.net_wm_action_change_desktop,
            atoms.net_wm_action_stick,
        ],
    );
}

pub fn set_wm_state_property(conn: &RustConnection, atoms: &Atoms, window: Window, state: u32) {
    cardinals(conn, window, atoms.wm_state, &[state, 0]);
}

pub fn set_net_wm_state(conn: &RustConnection, atoms: &Atoms, window: Window, flags: &Flags) {
    let mut values = Vec::new();
    if flags.fullscreen {
        values.push(atoms.net_wm_state_fullscreen);
    }
    if flags.maximized {
        values.push(atoms.net_wm_state_maximized_vert);
        values.push(atoms.net_wm_state_maximized_horz);
    }
    if flags.minimized {
        values.push(atoms.net_wm_state_hidden);
    }
    if flags.sticky {
        values.push(atoms.net_wm_state_sticky);
    }
    if flags.urgent {
        values.push(atoms.net_wm_state_demands_attention);
    }
    atom_list(conn, window, atoms.net_wm_state, &values);
    let state = if flags.minimized {
        ICONIC_STATE
    } else {
        NORMAL_STATE
    };
    set_wm_state_property(conn, atoms, window, state);
}

pub fn set_desktop_index(conn: &RustConnection, atoms: &Atoms, window: Window, index: u32) {
    cardinals(conn, window, atoms.net_wm_desktop, &[index]);
}

pub fn set_client_list(conn: &RustConnection, atoms: &Atoms, root: Window, list: &[Window]) {
    windows(conn, root, atoms.net_client_list, list);
    windows(conn, root, atoms.net_client_list_stacking, list);
}

pub fn set_active_window(
    conn: &RustConnection,
    atoms: &Atoms,
    root: Window,
    window: Option<Window>,
) {
    windows(conn, root, atoms.net_active_window, &[window.unwrap_or(0)]);
}

pub struct RootState {
    pub count: u32,
    pub current: u32,
    pub work_area: (i32, i32, i32, i32),
    pub viewport: (i32, i32),
    pub names: Vec<String>,
}

pub fn set_desktop_state(conn: &RustConnection, atoms: &Atoms, root: Window, state: RootState) {
    cardinals(conn, root, atoms.net_number_of_desktops, &[state.count]);
    cardinals(conn, root, atoms.net_current_desktop, &[state.current]);
    let (x, y, width, height) = state.work_area;
    cardinals(
        conn,
        root,
        atoms.net_work_area,
        &[
            x.max(0) as u32,
            y.max(0) as u32,
            width.max(0) as u32,
            height.max(0) as u32,
        ],
    );
    let (view_x, view_y) = state.viewport;
    cardinals(
        conn,
        root,
        atoms.net_desktop_viewport,
        &[view_x.max(0) as u32, view_y.max(0) as u32],
    );
    let mut bytes = Vec::new();
    for name in &state.names {
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(0);
    }
    let _ = change_property(
        conn,
        PropMode::REPLACE,
        root,
        atoms.net_desktop_names,
        atoms.utf8_string,
        8,
        bytes.len() as u32,
        &bytes,
    );
}

pub fn clear_root_properties(conn: &RustConnection, atoms: &Atoms, root: Window) {
    for property in [
        atoms.net_supporting_wm_check,
        atoms.net_supported,
        atoms.net_wm_name,
        atoms.net_desktop_names,
        atoms.net_number_of_desktops,
        atoms.net_current_desktop,
        atoms.net_work_area,
        atoms.net_desktop_viewport,
        atoms.net_client_list,
        atoms.net_client_list_stacking,
        atoms.net_active_window,
    ] {
        delete(conn, root, property);
    }
}

pub fn clear_client_properties(conn: &RustConnection, atoms: &Atoms, window: Window) {
    for property in [
        atoms.wm_state,
        atoms.net_wm_state,
        atoms.net_frame_extents,
        atoms.net_wm_allowed_actions,
        atoms.net_wm_desktop,
    ] {
        delete(conn, window, property);
    }
}
