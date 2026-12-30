use std::collections::BTreeSet;

use satuk::bindings::{Action, Chord, Key, Modifiers};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    GrabMode, Keycode, Keysym, ModMask, Window, get_keyboard_mapping, get_modifier_mapping,
    grab_key, ungrab_key,
};
use x11rb::rust_connection::RustConnection;

const KEYSYM_SPACE: Keysym = 0x0020;
const KEYSYM_RETURN: Keysym = 0xff0d;
const KEYSYM_ESCAPE: Keysym = 0xff1b;
const KEYSYM_TAB: Keysym = 0xff09;
const KEYSYM_BACKSPACE: Keysym = 0xff08;
const KEYSYM_DELETE: Keysym = 0xffff;
const KEYSYM_INSERT: Keysym = 0xff63;
const KEYSYM_PAUSE: Keysym = 0xff13;
const KEYSYM_PRINT: Keysym = 0xff61;
const KEYSYM_MENU: Keysym = 0xff67;
const KEYSYM_HOME: Keysym = 0xff50;
const KEYSYM_END: Keysym = 0xff57;
const KEYSYM_PAGE_UP: Keysym = 0xff55;
const KEYSYM_PAGE_DOWN: Keysym = 0xff56;
const KEYSYM_LEFT: Keysym = 0xff51;
const KEYSYM_RIGHT: Keysym = 0xff53;
const KEYSYM_UP: Keysym = 0xff52;
const KEYSYM_DOWN: Keysym = 0xff54;
const KEYSYM_CAPS_LOCK: Keysym = 0xffe5;
const KEYSYM_SHIFT_LOCK: Keysym = 0xffe6;
const KEYSYM_NUM_LOCK: Keysym = 0xff7f;
const KEYSYM_SCROLL_LOCK: Keysym = 0xff14;
const KEYSYM_SHIFT_L: Keysym = 0xffe1;
const KEYSYM_SHIFT_R: Keysym = 0xffe2;
const KEYSYM_CONTROL_L: Keysym = 0xffe3;
const KEYSYM_CONTROL_R: Keysym = 0xffe4;
const KEYSYM_ALT_L: Keysym = 0xffe9;
const KEYSYM_ALT_R: Keysym = 0xffea;
const KEYSYM_SUPER_L: Keysym = 0xffeb;
const KEYSYM_SUPER_R: Keysym = 0xffec;
const KEYSYM_HYPER_L: Keysym = 0xffed;
const KEYSYM_HYPER_R: Keysym = 0xffee;
const KEYSYM_META_L: Keysym = 0xffe7;
const KEYSYM_META_R: Keysym = 0xffe8;
const KEYSYM_FIRST_FUNCTION: Keysym = 0xffbe;
const BUTTON_MASKS: u16 = 0x1f00;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Masks {
    pub shift: u16,
    pub lock: u16,
    pub control: u16,
    pub alt: u16,
    pub super_key: u16,
    pub numlock: u16,
    pub scrolllock: u16,
}

impl Masks {
    fn defaults() -> Masks {
        Masks {
            shift: ModMask::SHIFT.into(),
            lock: ModMask::LOCK.into(),
            control: ModMask::CONTROL.into(),
            alt: ModMask::M1.into(),
            super_key: ModMask::M4.into(),
            numlock: ModMask::M2.into(),
            scrolllock: ModMask::M3.into(),
        }
    }

    pub fn ignored(&self) -> Vec<u16> {
        let mut masks = vec![self.lock, self.numlock, self.scrolllock];
        masks.sort_unstable();
        masks.dedup();
        masks.retain(|mask| *mask != 0);
        masks
    }
}

pub struct Keys {
    min_keycode: Keycode,
    per_keycode: usize,
    keysyms: Vec<Keysym>,
    masks: Masks,
    ignored: Vec<u16>,
    pressed: BTreeSet<Keycode>,
    grabbed: Vec<(Keycode, ModMask)>,
}

impl Default for Keys {
    fn default() -> Keys {
        Keys::new()
    }
}

impl Keys {
    pub fn new() -> Keys {
        Keys {
            min_keycode: 0,
            per_keycode: 0,
            keysyms: Vec::new(),
            masks: Masks::defaults(),
            ignored: Vec::new(),
            pressed: BTreeSet::new(),
            grabbed: Vec::new(),
        }
    }

    pub fn masks(&self) -> Masks {
        self.masks
    }

    pub fn refresh(&mut self, conn: &RustConnection) {
        let setup = conn.setup();
        let min = setup.min_keycode;
        let max = setup.max_keycode;
        if min == 0 || max < min {
            return;
        }
        let count = max - min + 1;
        let reply = match get_keyboard_mapping(conn, min, count) {
            Ok(cookie) => match cookie.reply() {
                Ok(reply) => reply,
                Err(_) => return,
            },
            Err(_) => return,
        };
        let per = usize::from(reply.keysyms_per_keycode.max(1));
        self.min_keycode = min;
        self.per_keycode = per;
        self.keysyms = reply.keysyms;
        if let Ok(cookie) = get_modifier_mapping(conn)
            && let Ok(mapping) = cookie.reply()
        {
            self.classify_modifiers(&mapping.keycodes);
        }
        self.ignored = self.masks.ignored();
    }

    fn classify_modifiers(&mut self, keycodes: &[Keycode]) {
        let per = (keycodes.len() / 8).max(1);
        let mut masks = Masks::defaults();
        for (index, group) in keycodes.chunks(per).enumerate() {
            let mut assigned = false;
            for keycode in group {
                for keysym in self.keysyms_of(*keycode).iter().copied() {
                    match keysym {
                        KEYSYM_SHIFT_L | KEYSYM_SHIFT_R => {
                            masks.shift = 1 << index;
                            assigned = true;
                        }
                        KEYSYM_CONTROL_L | KEYSYM_CONTROL_R => {
                            masks.control = 1 << index;
                            assigned = true;
                        }
                        KEYSYM_CAPS_LOCK | KEYSYM_SHIFT_LOCK => {
                            masks.lock = 1 << index;
                            assigned = true;
                        }
                        KEYSYM_NUM_LOCK => {
                            masks.numlock = 1 << index;
                            assigned = true;
                        }
                        KEYSYM_SCROLL_LOCK => {
                            masks.scrolllock = 1 << index;
                            assigned = true;
                        }
                        KEYSYM_ALT_L | KEYSYM_ALT_R => {
                            masks.alt = 1 << index;
                            assigned = true;
                        }
                        KEYSYM_SUPER_L | KEYSYM_SUPER_R | KEYSYM_HYPER_L | KEYSYM_HYPER_R
                        | KEYSYM_META_L | KEYSYM_META_R => {
                            masks.super_key = 1 << index;
                            assigned = true;
                        }
                        _ => {}
                    }
                    if assigned {
                        break;
                    }
                }
                if assigned {
                    break;
                }
            }
        }
        self.masks = masks;
    }

    fn keysyms_of(&self, keycode: Keycode) -> &[Keysym] {
        if self.per_keycode == 0 || keycode < self.min_keycode {
            return &[];
        }
        let index = (keycode - self.min_keycode) as usize;
        let start = index * self.per_keycode;
        let end = (start + self.per_keycode).min(self.keysyms.len());
        if start >= end {
            return &[];
        }
        &self.keysyms[start..end]
    }

    pub fn chord(&self, state: u16, keycode: Keycode) -> Option<Chord> {
        let clean =
            state & !BUTTON_MASKS & !self.masks.lock & !self.masks.numlock & !self.masks.scrolllock;
        let mut mods = Modifiers::NONE;
        if clean & self.masks.shift != 0 {
            mods |= Modifiers::SHIFT;
        }
        if clean & self.masks.control != 0 {
            mods |= Modifiers::CTRL;
        }
        if clean & self.masks.alt != 0 {
            mods |= Modifiers::ALT;
        }
        if clean & self.masks.super_key != 0 {
            mods |= Modifiers::SUPER;
        }
        let keysym = self
            .keysyms_of(keycode)
            .iter()
            .copied()
            .find_map(key_for_keysym)?;
        Some(Chord::new(mods, keysym))
    }

    pub fn keycode_for_key(&self, key: Key) -> Option<Keycode> {
        let wanted = keysym_for_key(key)?;
        for offset in 0..self.keysyms.len() / self.per_keycode.max(1) {
            let keycode = self.min_keycode + offset as Keycode;
            if self.keysyms_of(keycode).contains(&wanted) {
                return Some(keycode);
            }
        }
        None
    }

    pub fn grab_chords(&mut self, conn: &RustConnection, root: Window, chords: &[(Chord, Action)]) {
        for (keycode, mask) in self.grabbed.drain(..) {
            let _ = ungrab_key(conn, keycode, root, mask);
        }
        for (chord, _) in chords {
            let Some(keycode) = self.keycode_for_key(chord.key) else {
                continue;
            };
            let mut base = 0u16;
            if chord.mods.contains(Modifiers::SHIFT) {
                base |= self.masks.shift;
            }
            if chord.mods.contains(Modifiers::CTRL) {
                base |= self.masks.control;
            }
            if chord.mods.contains(Modifiers::ALT) {
                base |= self.masks.alt;
            }
            if chord.mods.contains(Modifiers::SUPER) {
                base |= self.masks.super_key;
            }
            for combo in self.combos() {
                let mask = ModMask::from(base | combo);
                if grab_key(
                    conn,
                    true,
                    root,
                    mask,
                    keycode,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )
                .is_ok()
                {
                    self.grabbed.push((keycode, mask));
                }
            }
        }
    }

    fn combos(&self) -> Vec<u16> {
        let mut combos = vec![0u16];
        for mask in &self.ignored {
            let mut next = combos.clone();
            for existing in &combos {
                next.push(existing | mask);
            }
            combos = next;
        }
        combos
    }

    pub fn press(&mut self, keycode: Keycode) -> bool {
        self.pressed.insert(keycode)
    }

    pub fn release(&mut self, keycode: Keycode) {
        self.pressed.remove(&keycode);
    }

    pub fn forget_all(&mut self) {
        self.pressed.clear();
    }

    pub fn release_all(&mut self, conn: &RustConnection, root: Window) {
        for (keycode, mask) in self.grabbed.drain(..) {
            let _ = ungrab_key(conn, keycode, root, mask);
        }
        self.pressed.clear();
    }
}

fn key_for_keysym(keysym: Keysym) -> Option<Key> {
    match keysym {
        KEYSYM_SPACE => Some(Key::Space),
        KEYSYM_RETURN => Some(Key::Return),
        KEYSYM_ESCAPE => Some(Key::Escape),
        KEYSYM_TAB => Some(Key::Tab),
        KEYSYM_BACKSPACE => Some(Key::BackSpace),
        KEYSYM_DELETE => Some(Key::Delete),
        KEYSYM_INSERT => Some(Key::Insert),
        KEYSYM_PAUSE => Some(Key::Pause),
        KEYSYM_PRINT => Some(Key::Print),
        KEYSYM_MENU => Some(Key::Menu),
        KEYSYM_HOME => Some(Key::Home),
        KEYSYM_END => Some(Key::End),
        KEYSYM_PAGE_UP => Some(Key::PageUp),
        KEYSYM_PAGE_DOWN => Some(Key::PageDown),
        KEYSYM_LEFT => Some(Key::Left),
        KEYSYM_RIGHT => Some(Key::Right),
        KEYSYM_UP => Some(Key::Up),
        KEYSYM_DOWN => Some(Key::Down),
        KEYSYM_CAPS_LOCK => Some(Key::CapsLock),
        KEYSYM_NUM_LOCK => Some(Key::NumLock),
        KEYSYM_SCROLL_LOCK => Some(Key::ScrollLock),
        KEYSYM_FIRST_FUNCTION..=0xffd5 => {
            let number = (keysym - KEYSYM_FIRST_FUNCTION + 1) as u8;
            Some(Key::F(number))
        }
        0x0021..=0x007e => {
            let character = char::from_u32(keysym)?;
            let upper = character.to_ascii_uppercase();
            Some(Key::Char(upper))
        }
        _ => None,
    }
}

fn keysym_for_key(key: Key) -> Option<Keysym> {
    match key {
        Key::Char(value) => {
            if value.is_ascii_alphabetic() {
                Some(value.to_ascii_lowercase() as Keysym)
            } else {
                Some(value as u32)
            }
        }
        Key::Space => Some(KEYSYM_SPACE),
        Key::Return => Some(KEYSYM_RETURN),
        Key::Escape => Some(KEYSYM_ESCAPE),
        Key::Tab => Some(KEYSYM_TAB),
        Key::BackSpace => Some(KEYSYM_BACKSPACE),
        Key::Delete => Some(KEYSYM_DELETE),
        Key::Insert => Some(KEYSYM_INSERT),
        Key::Pause => Some(KEYSYM_PAUSE),
        Key::Print => Some(KEYSYM_PRINT),
        Key::Menu => Some(KEYSYM_MENU),
        Key::Left => Some(KEYSYM_LEFT),
        Key::Right => Some(KEYSYM_RIGHT),
        Key::Up => Some(KEYSYM_UP),
        Key::Down => Some(KEYSYM_DOWN),
        Key::Home => Some(KEYSYM_HOME),
        Key::End => Some(KEYSYM_END),
        Key::PageUp => Some(KEYSYM_PAGE_UP),
        Key::PageDown => Some(KEYSYM_PAGE_DOWN),
        Key::CapsLock => Some(KEYSYM_CAPS_LOCK),
        Key::NumLock => Some(KEYSYM_NUM_LOCK),
        Key::ScrollLock => Some(KEYSYM_SCROLL_LOCK),
        Key::F(number) => {
            if (1..=24).contains(&number) {
                Some(KEYSYM_FIRST_FUNCTION + u32::from(number) - 1)
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{key_for_keysym, keysym_for_key};
    use satuk::bindings::{Chord, Key, Modifiers};

    #[test]
    fn named_keysyms_translate() {
        assert_eq!(key_for_keysym(0xff0d), Some(Key::Return));
        assert_eq!(key_for_keysym(0xff51), Some(Key::Left));
        assert_eq!(key_for_keysym(0x20), Some(Key::Space));
        assert_eq!(key_for_keysym(0x31), Some(Key::Char('1')));
        assert_eq!(key_for_keysym(0x72), Some(Key::Char('R')));
        assert_eq!(key_for_keysym(0xffbe), Some(Key::F(1)));
        assert_eq!(key_for_keysym(0xffd5), Some(Key::F(24)));
        assert_eq!(key_for_keysym(0x1008ff13), None);
    }

    #[test]
    fn keys_translate_to_keysyms() {
        assert_eq!(keysym_for_key(Key::Return), Some(0xff0d));
        assert_eq!(keysym_for_key(Key::Space), Some(0x20));
        assert_eq!(keysym_for_key(Key::Char('A')), Some(0x61));
        assert_eq!(keysym_for_key(Key::Char('1')), Some(0x31));
        assert_eq!(keysym_for_key(Key::F(12)), Some(0xffc9));
    }

    #[test]
    fn chords_round_trip_through_the_tables() {
        let chord = Chord::new(Modifiers::SUPER | Modifiers::SHIFT, Key::Space);
        assert_eq!(
            keysym_for_key(chord.key).and_then(key_for_keysym),
            Some(chord.key)
        );
        let chord = Chord::new(Modifiers::SUPER, Key::Char('R'));
        assert_eq!(
            keysym_for_key(chord.key).and_then(key_for_keysym),
            Some(chord.key)
        );
    }
}
