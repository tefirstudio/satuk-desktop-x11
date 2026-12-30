use satuk::geometry::Rect;
use satuk::window::{Kind, WindowId};

pub struct Client {
    pub id: WindowId,
    pub window: u32,
    pub rect: Rect,
    pub unmap_count: u32,
    pub input_hint: Option<bool>,
    pub take_focus: bool,
    pub delete_window: bool,
    pub kind: Kind,
}

impl Client {
    pub fn accepts_input_focus(&self) -> bool {
        self.input_hint.unwrap_or(true)
    }
}

pub struct Unmanaged {
    pub id: WindowId,
    pub window: u32,
    pub strut: Option<[i32; 4]>,
}
