use satuk::geometry::Rect;
use satuk::output::{Output, OutputId, Transform};
use x11rb::protocol::randr;
use x11rb::protocol::xproto::Window;
use x11rb::rust_connection::RustConnection;

pub fn init(conn: &RustConnection, root: Window) -> bool {
    if !randr::query_version(conn, 1, 3)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .is_some()
    {
        return false;
    }
    randr::select_input(
        conn,
        root,
        randr::NotifyMask::SCREEN_CHANGE
            | randr::NotifyMask::CRTC_CHANGE
            | randr::NotifyMask::OUTPUT_CHANGE,
    )
    .is_ok()
}

pub fn enumerate(conn: &RustConnection, root: Window, screen: (i32, i32)) -> Vec<Output> {
    let resources = randr::get_screen_resources(conn, root)
        .ok()
        .and_then(|cookie| cookie.reply().ok());
    let Some(resources) = resources else {
        return fallback(screen);
    };
    let timestamp = resources.config_timestamp;
    let primary = randr::get_output_primary(conn, root)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| reply.output)
        .unwrap_or(0);
    let mut outputs = Vec::new();
    for id in resources.outputs {
        let Some(info) = randr::get_output_info(conn, id, timestamp)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        else {
            continue;
        };
        if info.connection != randr::Connection::CONNECTED {
            continue;
        }
        let crtc = if info.crtc != 0 {
            info.crtc
        } else {
            match info.crtcs.first() {
                Some(&crtc) => crtc,
                None => continue,
            }
        };
        let Some(geometry) = randr::get_crtc_info(conn, crtc, timestamp)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        else {
            continue;
        };
        if geometry.width == 0 || geometry.height == 0 {
            continue;
        }
        let name = String::from_utf8_lossy(&info.name).to_string();
        let logical = Rect::new(
            i32::from(geometry.x),
            i32::from(geometry.y),
            i32::from(geometry.width),
            i32::from(geometry.height),
        );
        let mut output = Output::new(OutputId(id), name, logical, satuk::geometry::Scale::ONE);
        output.transform = transform_for(geometry.rotation);
        output.primary = id == primary;
        outputs.push(output);
    }
    if outputs.is_empty() {
        return fallback(screen);
    }
    if !outputs.iter().any(|output| output.primary)
        && let Some(first) = outputs.first_mut()
    {
        first.primary = true;
    }
    outputs
}

fn fallback(screen: (i32, i32)) -> Vec<Output> {
    let mut output = Output::new(
        OutputId(0),
        "screen",
        Rect::new(0, 0, screen.0, screen.1),
        satuk::geometry::Scale::ONE,
    );
    output.primary = true;
    vec![output]
}

fn transform_for(rotation: randr::Rotation) -> Transform {
    let flipped = rotation & (randr::Rotation::REFLECT_X | randr::Rotation::REFLECT_Y)
        != randr::Rotation::default();
    let base = if rotation & randr::Rotation::ROTATE90 == randr::Rotation::ROTATE90 {
        Transform::Rot90
    } else if rotation & randr::Rotation::ROTATE180 == randr::Rotation::ROTATE180 {
        Transform::Rot180
    } else if rotation & randr::Rotation::ROTATE270 == randr::Rotation::ROTATE270 {
        Transform::Rot270
    } else {
        Transform::Normal
    };
    if !flipped {
        return base;
    }
    match base {
        Transform::Normal => Transform::Flipped,
        Transform::Rot90 => Transform::FlippedRot90,
        Transform::Rot180 => Transform::FlippedRot180,
        Transform::Rot270 => Transform::FlippedRot270,
        other => other,
    }
}
