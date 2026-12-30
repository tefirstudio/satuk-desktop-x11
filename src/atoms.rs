use x11rb::errors::ConnectionError;
use x11rb::protocol::xproto::{Atom, intern_atom};
use x11rb::rust_connection::RustConnection;

macro_rules! atoms {
    ($($field:ident => $name:literal),* $(,)?) => {
        #[derive(Debug, Clone, Copy)]
        pub struct Atoms {
            pub wm_s: Atom,
            $(pub $field: Atom,)*
        }

        impl Atoms {
            const NAMES: &'static [&'static str] = &[$($name,)*];

            pub fn intern(conn: &RustConnection, screen: usize) -> Result<Atoms, ConnectionError> {
                let mut names: Vec<String> = Self::NAMES.iter().map(|name| (*name).to_string()).collect();
                names.push(format!("WM_S{screen}"));
                let mut atoms = Atoms { wm_s: 0, $($field: 0,)* };
                let mut cookies = Vec::with_capacity(names.len());
                for name in &names {
                    cookies.push(intern_atom(conn, false, name.as_bytes())?);
                }
                let mut fields = [$(&mut atoms.$field,)* &mut atoms.wm_s];
                for (target, cookie) in fields.iter_mut().zip(cookies) {
                    if let Ok(reply) = cookie.reply() {
                        **target = reply.atom;
                    }
                }
                Ok(atoms)
            }
        }
    };
}

atoms! {
    wm_protocols => "WM_PROTOCOLS",
    wm_delete_window => "WM_DELETE_WINDOW",
    wm_take_focus => "WM_TAKE_FOCUS",
    wm_change_state => "WM_CHANGE_STATE",
    wm_state => "WM_STATE",
    wm_name => "WM_NAME",
    wm_class => "WM_CLASS",
    wm_transient_for => "WM_TRANSIENT_FOR",
    wm_normal_hints => "WM_NORMAL_HINTS",
    wm_hints => "WM_HINTS",
    utf8_string => "UTF8_STRING",
    net_supported => "_NET_SUPPORTED",
    net_supporting_wm_check => "_NET_SUPPORTING_WM_CHECK",
    net_wm_name => "_NET_WM_NAME",
    net_desktop_names => "_NET_DESKTOP_NAMES",
    net_number_of_desktops => "_NET_NUMBER_OF_DESKTOPS",
    net_current_desktop => "_NET_CURRENT_DESKTOP",
    net_work_area => "_NET_WORK_AREA",
    net_desktop_viewport => "_NET_DESKTOP_VIEWPORT",
    net_client_list => "_NET_CLIENT_LIST",
    net_client_list_stacking => "_NET_CLIENT_LIST_STACKING",
    net_active_window => "_NET_ACTIVE_WINDOW",
    net_close_window => "_NET_CLOSE_WINDOW",
    net_wm_state => "_NET_WM_STATE",
    net_wm_state_fullscreen => "_NET_WM_STATE_FULLSCREEN",
    net_wm_state_maximized_vert => "_NET_WM_STATE_MAXIMIZED_VERT",
    net_wm_state_maximized_horz => "_NET_WM_STATE_MAXIMIZED_HORZ",
    net_wm_state_hidden => "_NET_WM_STATE_HIDDEN",
    net_wm_state_sticky => "_NET_WM_STATE_STICKY",
    net_wm_state_demands_attention => "_NET_WM_STATE_DEMANDS_ATTENTION",
    net_frame_extents => "_NET_FRAME_EXTENTS",
    net_wm_allowed_actions => "_NET_WM_ALLOWED_ACTIONS",
    net_wm_action_move => "_NET_WM_ACTION_MOVE",
    net_wm_action_resize => "_NET_WM_ACTION_RESIZE",
    net_wm_action_minimize => "_NET_WM_ACTION_MINIMIZE",
    net_wm_action_fullscreen => "_NET_WM_ACTION_FULLSCREEN",
    net_wm_action_maximize_horz => "_NET_WM_ACTION_MAXIMIZE_HORZ",
    net_wm_action_maximize_vert => "_NET_WM_ACTION_MAXIMIZE_VERT",
    net_wm_action_close => "_NET_WM_ACTION_CLOSE",
    net_wm_action_change_desktop => "_NET_WM_ACTION_CHANGE_DESKTOP",
    net_wm_action_stick => "_NET_WM_ACTION_STICK",
    net_wm_desktop => "_NET_WM_DESKTOP",
    net_wm_window_type => "_NET_WM_WINDOW_TYPE",
    net_wm_window_type_normal => "_NET_WM_WINDOW_TYPE_NORMAL",
    net_wm_window_type_dialog => "_NET_WM_WINDOW_TYPE_DIALOG",
    net_wm_window_type_utility => "_NET_WM_WINDOW_TYPE_UTILITY",
    net_wm_window_type_toolbar => "_NET_WM_WINDOW_TYPE_TOOLBAR",
    net_wm_window_type_splash => "_NET_WM_WINDOW_TYPE_SPLASH",
    net_wm_window_type_dock => "_NET_WM_WINDOW_TYPE_DOCK",
    net_wm_window_type_desktop => "_NET_WM_WINDOW_TYPE_DESKTOP",
    net_wm_window_type_menu => "_NET_WM_WINDOW_TYPE_MENU",
    net_wm_window_type_popup_menu => "_NET_WM_WINDOW_TYPE_POPUP_MENU",
    net_wm_window_type_tooltip => "_NET_WM_WINDOW_TYPE_TOOLTIP",
    net_wm_window_type_combo => "_NET_WM_WINDOW_TYPE_COMBO",
    net_wm_window_type_dnd => "_NET_WM_WINDOW_TYPE_DND",
    net_wm_window_type_notification => "_NET_WM_WINDOW_TYPE_NOTIFICATION",
    net_wm_strut => "_NET_WM_STRUT",
    net_wm_strut_partial => "_NET_WM_STRUT_PARTIAL",
}

impl Atoms {
    pub fn supported(&self) -> Vec<Atom> {
        vec![
            self.net_supporting_wm_check,
            self.net_wm_name,
            self.net_supported,
            self.net_desktop_names,
            self.net_number_of_desktops,
            self.net_current_desktop,
            self.net_work_area,
            self.net_desktop_viewport,
            self.net_client_list,
            self.net_client_list_stacking,
            self.net_active_window,
            self.net_close_window,
            self.net_wm_state,
            self.net_wm_state_fullscreen,
            self.net_wm_state_maximized_vert,
            self.net_wm_state_maximized_horz,
            self.net_wm_state_hidden,
            self.net_wm_state_sticky,
            self.net_wm_state_demands_attention,
            self.net_frame_extents,
            self.net_wm_allowed_actions,
            self.net_wm_action_move,
            self.net_wm_action_resize,
            self.net_wm_action_minimize,
            self.net_wm_action_fullscreen,
            self.net_wm_action_maximize_horz,
            self.net_wm_action_maximize_vert,
            self.net_wm_action_close,
            self.net_wm_action_change_desktop,
            self.net_wm_action_stick,
            self.net_wm_desktop,
            self.net_wm_window_type,
            self.net_wm_window_type_normal,
            self.net_wm_window_type_dialog,
            self.net_wm_window_type_utility,
            self.net_wm_window_type_toolbar,
            self.net_wm_window_type_splash,
            self.net_wm_window_type_dock,
            self.net_wm_window_type_desktop,
            self.net_wm_strut,
            self.net_wm_strut_partial,
        ]
    }
}
