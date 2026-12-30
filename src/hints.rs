use x11rb::protocol::xproto::{Atom, ConnectionExt, GetPropertyReply};
use x11rb::rust_connection::RustConnection;

pub fn cardinals(conn: &RustConnection, window: u32, property: Atom) -> Option<Vec<u32>> {
    let reply = property_reply(conn, window, property)?;
    if reply.format != 32 {
        return None;
    }
    let value = reply.value;
    let mut numbers = Vec::with_capacity(value.len() / 4);
    for chunk in value.as_chunks::<4>().0 {
        numbers.push(u32::from_ne_bytes(*chunk));
    }
    Some(numbers)
}

pub fn text(conn: &RustConnection, window: u32, property: Atom) -> Option<String> {
    let reply = property_reply(conn, window, property)?;
    if reply.format != 8 {
        return None;
    }
    let value = String::from_utf8_lossy(&reply.value).to_string();
    let value = value.split('\u{0}').next().unwrap_or("").to_string();
    Some(value)
}

fn property_reply(conn: &RustConnection, window: u32, property: Atom) -> Option<GetPropertyReply> {
    let cookie = conn
        .get_property(false, window, property, 0u32, 0, u32::MAX / 4)
        .ok()?;
    let reply = cookie.reply().ok()?;
    if reply.type_ == 0 {
        return None;
    }
    Some(reply)
}

pub fn read_class(conn: &RustConnection, window: u32, atom: Atom) -> (String, String) {
    let reply = conn
        .get_property(false, window, atom, 0u32, 0, 1024)
        .ok()
        .and_then(|cookie| cookie.reply().ok());
    let Some(reply) = reply.filter(|reply| reply.format == 8) else {
        return (String::new(), String::new());
    };
    let value = String::from_utf8_lossy(&reply.value).to_string();
    let mut parts = value.split('\u{0}').filter(|part| !part.is_empty());
    let instance = parts.next().unwrap_or("").to_string();
    let class = parts.next().unwrap_or("").to_string();
    (instance, class)
}

pub fn read_title(
    conn: &RustConnection,
    window: u32,
    net_name: Atom,
    wm_name: Atom,
) -> Option<String> {
    let net = text(conn, window, net_name).filter(|value| !value.is_empty());
    if let Some(title) = net {
        return Some(title);
    }
    let reply = conn
        .get_property(false, window, wm_name, 0u32, 0, 1024)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .filter(|reply| reply.format == 8 && reply.type_ != 0)?;
    let value = String::from_utf8_lossy(&reply.value).to_string();
    Some(value.split('\u{0}').next().unwrap_or("").to_string())
}

pub fn read_window_type(conn: &RustConnection, window: u32, atom: Atom) -> Option<Vec<Atom>> {
    cardinals(conn, window, atom)
}

pub fn read_transient_for(conn: &RustConnection, window: u32, atom: Atom) -> Option<u32> {
    cardinals(conn, window, atom)
        .and_then(|values| values.first().copied())
        .filter(|value| *value != 0)
}

pub fn read_minimum_size(conn: &RustConnection, window: u32, atom: Atom) -> Option<(i32, i32)> {
    const PMIN_SIZE: u32 = 1 << 4;
    let values = cardinals(conn, window, atom)?;
    if values.len() < 7 {
        return None;
    }
    if values[0] & PMIN_SIZE == 0 {
        return None;
    }
    let width = i32::try_from(values[5]).unwrap_or(0);
    let height = i32::try_from(values[6]).unwrap_or(0);
    Some((width.max(0), height.max(0)))
}

pub struct WmHints {
    pub input: Option<bool>,
    pub urgent: bool,
    pub initial_state: Option<u32>,
}

pub fn read_wm_hints(conn: &RustConnection, window: u32, atom: Atom) -> Option<WmHints> {
    const INPUT_HINT: u32 = 1;
    const STATE_HINT: u32 = 1 << 1;
    const URGENCY_HINT: u32 = 1 << 8;
    let values = cardinals(conn, window, atom)?;
    if values.len() < 3 {
        return None;
    }
    let flags = values[0];
    let input = if flags & INPUT_HINT != 0 {
        Some(values[1] != 0)
    } else {
        None
    };
    let initial_state = if flags & STATE_HINT != 0 {
        Some(values[2])
    } else {
        None
    };
    Some(WmHints {
        input,
        urgent: flags & URGENCY_HINT != 0,
        initial_state,
    })
}

pub fn read_protocols(conn: &RustConnection, window: u32, atom: Atom) -> Vec<Atom> {
    cardinals(conn, window, atom).unwrap_or_default()
}

pub struct SizeHints {
    pub minimum: (i32, i32),
    pub gravity: Option<u32>,
}

pub fn read_size_hints(conn: &RustConnection, window: u32, atom: Atom) -> Option<SizeHints> {
    const PMIN_SIZE: u32 = 1 << 4;
    const PWIN_GRAVITY: u32 = 1 << 9;
    let values = cardinals(conn, window, atom)?;
    if values.len() < 18 {
        return None;
    }
    let flags = values[0];
    let minimum = if flags & PMIN_SIZE != 0 {
        (
            i32::try_from(values[5]).unwrap_or(0).max(0),
            i32::try_from(values[6]).unwrap_or(0).max(0),
        )
    } else {
        (0, 0)
    };
    let gravity = if flags & PWIN_GRAVITY != 0 {
        Some(values[17])
    } else {
        None
    };
    Some(SizeHints { minimum, gravity })
}

pub fn normal_hints_bytes(minimum: (i32, i32)) -> Vec<u8> {
    const PMIN_SIZE: u32 = 1 << 4;
    const PWIN_GRAVITY: u32 = 1 << 9;
    let mut values = vec![0u32; 18];
    values[0] = PMIN_SIZE | PWIN_GRAVITY;
    values[5] = minimum.0.max(0) as u32;
    values[6] = minimum.1.max(0) as u32;
    values[17] = 1;
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for value in values {
        bytes.extend_from_slice(&value.to_ne_bytes());
    }
    bytes
}
