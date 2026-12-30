use std::collections::BTreeMap;

use satuk::geometry::{Edges, Rect};
use satuk::output::OutputId;

pub fn parse(partial: &[u32]) -> Option<[i32; 4]> {
    if partial.len() < 4 {
        return None;
    }
    let to_i32 = |value: u32| i32::try_from(value).unwrap_or(0).max(0);
    Some([
        to_i32(partial[0]),
        to_i32(partial[1]),
        to_i32(partial[2]),
        to_i32(partial[3]),
    ])
}

pub fn union(
    struts: &[[i32; 4]],
    screen: (i32, i32),
    outputs: &[(OutputId, Rect)],
) -> BTreeMap<OutputId, Edges> {
    let mut result: BTreeMap<OutputId, Edges> = BTreeMap::new();
    let (screen_w, screen_h) = screen;
    for (id, _) in outputs {
        result.insert(*id, Edges::default());
    }
    for strut in struts {
        let [left, right, top, bottom] = *strut;
        if left > 0 {
            let region = Rect::new(0, 0, left, screen_h);
            apply_edge(&mut result, outputs, region, |edges, amount| {
                edges.left = edges.left.max(amount)
            });
        }
        if right > 0 {
            let region = Rect::new(screen_w - right, 0, right, screen_h);
            apply_edge(&mut result, outputs, region, |edges, amount| {
                edges.right = edges.right.max(amount)
            });
        }
        if top > 0 {
            let region = Rect::new(0, 0, screen_w, top);
            apply_edge(&mut result, outputs, region, |edges, amount| {
                edges.top = edges.top.max(amount)
            });
        }
        if bottom > 0 {
            let region = Rect::new(0, screen_h - bottom, screen_w, bottom);
            apply_edge(&mut result, outputs, region, |edges, amount| {
                edges.bottom = edges.bottom.max(amount)
            });
        }
    }
    result
}

fn apply_edge(
    result: &mut BTreeMap<OutputId, Edges>,
    outputs: &[(OutputId, Rect)],
    region: Rect,
    apply: impl Fn(&mut Edges, i32),
) {
    for (id, logical) in outputs {
        if !region.intersects(*logical) {
            continue;
        }
        let amount = if region.w < region.h {
            region.w
        } else {
            region.h
        };
        if let Some(edges) = result.get_mut(id) {
            apply(edges, amount);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{parse, union};
    use satuk::geometry::{Edges, Rect};
    use satuk::output::OutputId;

    #[test]
    fn parse_reads_four_values_and_clamps() {
        assert_eq!(parse(&[10, 20, 30, 40]), Some([10, 20, 30, 40]));
        assert_eq!(parse(&[1, 2, 3]), None);
        assert_eq!(parse(&[0, 0, 0, 0]), Some([0, 0, 0, 0]));
    }

    #[test]
    fn union_picks_the_largest_edge_per_output() {
        let outputs = [(OutputId(1), Rect::new(0, 0, 1366, 768))];
        let struts = [[28, 0, 0, 0], [40, 0, 0, 0]];
        let reserved = union(&struts, (1366, 768), &outputs);
        assert_eq!(reserved.get(&OutputId(1)), Some(&Edges::new(0, 0, 0, 40)));
    }

    #[test]
    fn union_applies_to_touching_outputs_only() {
        let left = (OutputId(1), Rect::new(0, 0, 683, 768));
        let right = (OutputId(2), Rect::new(683, 0, 683, 768));
        let reserved = union(&[[50, 0, 0, 0]], (1366, 768), &[left, right]);
        assert_eq!(reserved.get(&OutputId(1)), Some(&Edges::new(0, 0, 0, 50)));
        assert_eq!(reserved.get(&OutputId(2)), Some(&Edges::new(0, 0, 0, 0)));
        let reserved = union(&[[0, 50, 0, 0]], (1366, 768), &[left, right]);
        assert_eq!(reserved.get(&OutputId(1)), Some(&Edges::new(0, 0, 0, 0)));
        assert_eq!(reserved.get(&OutputId(2)), Some(&Edges::new(0, 50, 0, 0)));
    }

    #[test]
    fn union_combines_horizontal_and_vertical_edges() {
        let outputs = [(OutputId(1), Rect::new(0, 0, 1366, 768))];
        let reserved = union(&[[0, 0, 32, 12]], (1366, 768), &outputs);
        assert_eq!(reserved.get(&OutputId(1)), Some(&Edges::new(32, 0, 12, 0)));
    }
}
