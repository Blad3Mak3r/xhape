//! Geometry and hit testing for the native graph canvas.

use xhape_project::graph::{Patch, ScopeView, ValueType, ViewEnd};

pub const WIDTH: f32 = 176.0;
pub const HEADER: f32 = 38.0;
pub const ROW: f32 = 30.0;
pub const VIEWER_WIDTH: f32 = 136.0;
pub const VIEWER_HEIGHT: f32 = VIEWER_WIDTH * 9.0 / 16.0;
const VIEWER_MARGIN: f32 = 4.0;
const STUB: f32 = 132.0;

#[derive(Clone, Copy, Debug, Default)]
pub struct Point(pub f32, pub f32);

#[derive(Clone, Copy)]
pub struct Viewport {
    pub offset: Point,
    pub scale: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            offset: Point(0.0, 0.0),
            scale: 1.0,
        }
    }
}

impl Viewport {
    pub fn to_canvas(self, Point(x, y): Point) -> Point {
        Point(
            (x - self.offset.0) / self.scale,
            (y - self.offset.1) / self.scale,
        )
    }

    pub fn to_screen(self, Point(x, y): Point) -> Point {
        Point(
            x * self.scale + self.offset.0,
            y * self.scale + self.offset.1,
        )
    }

    pub fn zoom(&mut self, at: Point, amount: f32) {
        let anchor = self.to_canvas(at);
        self.scale = (self.scale * amount).clamp(0.1, 3.0);
        self.offset = Point(at.0 - anchor.0 * self.scale, at.1 - anchor.1 * self.scale);
    }

    pub fn fit(&mut self, items: &[Item], Point(width, height): Point) {
        let Some(first) = items.first() else {
            *self = Self::default();
            return;
        };
        let (mut left, mut top) = (first.at.0, first.at.1);
        let (mut right, mut bottom) = (left + first.width(), top + first.height());
        for item in items {
            left = left.min(item.at.0);
            top = top.min(item.at.1);
            right = right.max(item.at.0 + item.width());
            bottom = bottom.max(item.at.1 + item.height());
        }
        self.scale = ((width - 64.0) / (right - left))
            .min((height - 64.0) / (bottom - top))
            .clamp(0.1, 3.0);
        self.offset = Point(
            (width - (left + right) * self.scale) / 2.0,
            (height - (top + bottom) * self.scale) / 2.0,
        );
    }
}

pub struct Port {
    pub node: String,
    pub input: Option<String>,
    pub label: String,
    pub image: bool,
    pub linked: bool,
    pub at: Point,
}

pub struct Item {
    pub id: String,
    pub label: String,
    pub at: Point,
    pub ports: Vec<Port>,
    pub image: bool,
    pub output: bool,
    pub selectable: bool,
    pub comment: bool,
    pub group: bool,
}

impl Item {
    pub fn width(&self) -> f32 {
        if self.selectable { WIDTH } else { STUB }
    }

    pub fn height(&self) -> f32 {
        if self.comment {
            110.0
        } else if !self.selectable {
            ROW
        } else {
            HEADER + self.viewer_space() + self.port_height() * self.ports.len().max(1) as f32
        }
    }

    pub fn viewer_space(&self) -> f32 {
        if self.image {
            VIEWER_HEIGHT + 2.0 * VIEWER_MARGIN
        } else {
            0.0
        }
    }

    /// Give the viewer space without needlessly growing the node beyond its existing layout.
    pub fn port_height(&self) -> f32 {
        if self.image { 17.0 } else { ROW }
    }

    /// The inset viewer's actual intersection with the viewport, before a frame is requested.
    pub fn viewer_visible(&self, view: Viewport, size: Point) -> bool {
        if !self.image || size.0 <= 0.0 || size.1 <= 0.0 {
            return false;
        }
        let Point(x, y) = view.to_screen(Point(
            self.at.0 + (WIDTH - VIEWER_WIDTH) / 2.0,
            self.at.1 + HEADER + VIEWER_MARGIN,
        ));
        let scale = view.scale;
        x < size.0
            && y < size.1
            && x + VIEWER_WIDTH * scale > 0.0
            && y + VIEWER_HEIGHT * scale > 0.0
    }

    fn port(&mut self, node: &str, input: Option<&str>, label: &str, ty: ValueType) {
        let header = if self.selectable {
            HEADER + self.viewer_space()
        } else {
            0.0
        };
        let row = self.ports.len() as f32;
        let x = if input.is_some() { 0.0 } else { self.width() };
        self.ports.push(Port {
            node: node.into(),
            input: input.map(str::to_owned),
            label: label.into(),
            image: ty == ValueType::Image,
            linked: false,
            at: Point(x, header + self.port_height() * (row + 0.5)),
        });
    }

    fn new(id: &str, label: &str, at: Point) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            at,
            ports: Vec::new(),
            image: false,
            output: false,
            selectable: true,
            comment: false,
            group: false,
        }
    }
}

#[derive(Default)]
pub struct Canvas {
    pub items: Vec<Item>,
    pub wires: Vec<(Point, Point, bool)>,
    wire_items: Vec<(String, String, String, String)>,
}

pub enum Hit<'a> {
    Port(&'a Port),
    Item(&'a Item),
    Empty,
}

impl Canvas {
    pub fn new(patch: &Patch, scope: &ScopeView, thumbnails: bool, top_level: bool) -> Self {
        let mut canvas = Self::default();
        for node in patch
            .nodes
            .iter()
            .filter(|node| scope.nodes.contains(&node.id))
        {
            let spec = node.kind.spec();
            let mut item = Item::new(&node.id, &kind_key(spec.kind), Point(node.x, node.y));
            item.image = thumbnails && spec.output == ValueType::Image;
            item.output = patch.output == node.id;
            item.port(&node.id, None, "", spec.output);
            for input in spec.inputs {
                if node.kind != xhape_project::graph::NodeKind::Media
                    || !matches!(input.name, "speed" | "offset")
                {
                    item.port(&node.id, Some(input.name), input.name, input.ty);
                }
            }
            canvas.items.push(item);
        }
        if top_level {
            for comment in &patch.comments {
                let mut item = Item::new(&comment.id, &comment.text, Point(comment.x, comment.y));
                item.comment = true;
                canvas.items.push(item);
            }
        }
        for group in &scope.groups {
            let mut item = Item::new(&group.id, &group.name, Point(group.x, group.y));
            item.output = group.contains_output;
            item.group = true;
            for port in group.outputs.iter().chain(&group.inputs) {
                item.port(&port.node, port.input.as_deref(), &port.name, port.ty);
            }
            canvas.items.push(item);
        }
        let left = canvas
            .items
            .iter()
            .map(|item| item.at.0)
            .reduce(f32::min)
            .unwrap_or_default();
        let right = canvas
            .items
            .iter()
            .map(|item| item.at.0 + WIDTH)
            .reduce(f32::max)
            .unwrap_or_default();
        let top = canvas
            .items
            .iter()
            .map(|item| item.at.1)
            .reduce(f32::min)
            .unwrap_or_default();
        for (index, inlet) in scope.inlets.iter().enumerate() {
            let mut item = Item::new(
                &inlet.id,
                &inlet.name,
                Point(left - STUB - 72.0, top + index as f32 * 54.0),
            );
            item.selectable = false;
            item.port(&inlet.source, None, "", inlet.ty);
            canvas.items.push(item);
        }
        for (index, outlet) in scope.outlets.iter().enumerate() {
            let mut item = Item::new(
                &outlet.id,
                "",
                Point(right + 72.0, top + index as f32 * 54.0),
            );
            item.selectable = false;
            let ty = patch
                .nodes
                .iter()
                .find(|node| node.id == outlet.node)
                .map_or(ValueType::Image, |node| node.kind.spec().output);
            item.port(&outlet.node, Some(""), "", ty);
            canvas.items.push(item);
        }
        for item in &mut canvas.items {
            for port in &mut item.ports {
                port.linked = if let Some(input) = &port.input {
                    input.is_empty()
                        || patch
                            .edges
                            .iter()
                            .any(|edge| edge.to == port.node && edge.input == *input)
                } else {
                    patch.edges.iter().any(|edge| edge.from == port.node)
                };
            }
        }
        for edge in &scope.edges {
            let Some((from, image)) = canvas.endpoint(&edge.from) else {
                continue;
            };
            let Some((to, _)) = canvas.endpoint(&edge.to) else {
                continue;
            };
            canvas.wire_items.push((
                edge.from.item.clone(),
                edge.to.item.clone(),
                edge.to.node.clone(),
                edge.to.port.clone().unwrap_or_default(),
            ));
            canvas.wires.push((from, to, image));
        }
        canvas
    }

    pub fn move_items(&mut self, selected: &[String], delta: Point) {
        let move_point = |point: &mut Point| {
            point.0 += delta.0;
            point.1 += delta.1;
        };
        for item in &mut self.items {
            if selected.contains(&item.id) {
                move_point(&mut item.at);
            }
        }
        for ((from, to, _), (from_item, to_item, _, _)) in
            self.wires.iter_mut().zip(&self.wire_items)
        {
            if selected.contains(from_item) {
                move_point(from);
            }
            if selected.contains(to_item) {
                move_point(to);
            }
        }
    }

    pub fn wire_hit(&self, view: Viewport, at: Point) -> Option<(&str, &str)> {
        self.wires.iter().zip(&self.wire_items).rev().find_map(
            |((from, to, _), (_, _, node, input))| {
                let Point(x, y) = view.to_screen(*from);
                let Point(tx, ty) = view.to_screen(*to);
                let curve = bend(x, tx);
                let mut last = Point(x, y);
                for step in 1..=24 {
                    let t = step as f32 / 24.0;
                    let u = 1.0 - t;
                    let next = Point(
                        u * u * u * x
                            + 3.0 * u * u * t * (x + curve)
                            + 3.0 * u * t * t * (tx - curve)
                            + t * t * t * tx,
                        u * u * u * y + 3.0 * u * u * t * y + 3.0 * u * t * t * ty + t * t * t * ty,
                    );
                    let dx = next.0 - last.0;
                    let dy = next.1 - last.1;
                    let projection = (((at.0 - last.0) * dx + (at.1 - last.1) * dy)
                        / (dx * dx + dy * dy).max(f32::EPSILON))
                    .clamp(0.0, 1.0);
                    if (at.0 - last.0 - projection * dx).hypot(at.1 - last.1 - projection * dy)
                        <= 6.0
                        && !input.is_empty()
                    {
                        return Some((node.as_str(), input.as_str()));
                    }
                    last = next;
                }
                None
            },
        )
    }

    fn endpoint(&self, end: &ViewEnd) -> Option<(Point, bool)> {
        let item = self.items.iter().find(|item| item.id == end.item)?;
        let port = item.ports.iter().find(|port| {
            port.node == end.node
                && (port.input == end.port
                    || (!item.selectable && port.input.as_deref() == Some("")))
        })?;
        Some((
            Point(item.at.0 + port.at.0, item.at.1 + port.at.1),
            port.image,
        ))
    }

    pub fn hit(&self, view: Viewport, at: Point) -> Hit<'_> {
        let Point(x, y) = view.to_canvas(at);
        for item in self.items.iter().rev() {
            let (dx, dy) = (x - item.at.0, y - item.at.1);
            let radius = 8.0 / view.scale;
            let nearest = item
                .ports
                .iter()
                .filter_map(|port| {
                    let x = dx - port.at.0;
                    let y = dy - port.at.1;
                    (x.abs() <= radius && y.abs() <= radius && port.input.as_deref() != Some(""))
                        .then_some((x * x + y * y, port))
                })
                .min_by(|(left, _), (right, _)| left.total_cmp(right));
            if let Some((_, port)) = nearest {
                return Hit::Port(port);
            }
            if item.selectable
                && (0.0..=item.width()).contains(&dx)
                && (0.0..=item.height()).contains(&dy)
            {
                return Hit::Item(item);
            }
        }
        Hit::Empty
    }
}

pub fn wire(Point(x, y): Point, Point(tx, ty): Point) -> String {
    let curve = bend(x, tx);
    format!("M{x} {y} C{} {y} {} {ty} {tx} {ty}", x + curve, tx - curve)
}

/// Scalar wires use the graph editor's 4:3 dash pattern. Sampling keeps the pattern uniform along bends.
pub fn wire_display(from: Point, to: Point, image: bool, zoom: f32) -> String {
    use std::fmt::Write as _;
    if image {
        return wire(from, to);
    }
    let Point(x, y) = from;
    let Point(tx, ty) = to;
    let curve = bend(x, tx);
    let mut previous = from;
    let mut commands = format!("M{x} {y} ");
    let mut drawing = true;
    let mut remaining = 4.0 * zoom;
    let steps = (((tx - x).abs() + (ty - y).abs() + curve * 2.0) / (3.0 * zoom))
        .ceil()
        .clamp(16.0, 512.0) as usize;
    for step in 1..=steps {
        let t = step as f32 / steps as f32;
        let u = 1.0 - t;
        let next = Point(
            u * u * u * x
                + 3.0 * u * u * t * (x + curve)
                + 3.0 * u * t * t * (tx - curve)
                + t * t * t * tx,
            u * u * u * y + 3.0 * u * u * t * y + 3.0 * u * t * t * ty + t * t * t * ty,
        );
        let mut length = (next.0 - previous.0).hypot(next.1 - previous.1);
        while length >= remaining {
            let at = remaining / length;
            previous = Point(
                previous.0 + at * (next.0 - previous.0),
                previous.1 + at * (next.1 - previous.1),
            );
            if drawing {
                let _ = write!(commands, "L{} {} ", previous.0, previous.1);
            } else {
                let _ = write!(commands, "M{} {} ", previous.0, previous.1);
            }
            drawing = !drawing;
            length -= remaining;
            remaining = if drawing { 4.0 } else { 3.0 } * zoom;
        }
        if drawing && length > 0.0 {
            let _ = write!(commands, "L{} {} ", next.0, next.1);
        }
        previous = next;
        remaining -= length;
    }
    commands
}

fn bend(x: f32, tx: f32) -> f32 {
    ((tx - x).abs() * 0.45).max(38.0)
}

pub fn kind_key(kind: xhape_project::graph::NodeKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_viewer_ports_choose_the_nearest_match_when_zoomed_out() {
        let mut item = Item::new("source", "Source", Point::default());
        item.image = true;
        item.port("source", Some("first"), "First", ValueType::Image);
        item.port("source", Some("second"), "Second", ValueType::Image);
        let port = item.ports[1].at;
        let view = Viewport {
            scale: 0.3,
            ..Viewport::default()
        };
        let canvas = Canvas {
            items: vec![item],
            ..Canvas::default()
        };
        let Hit::Port(held) = canvas.hit(view, view.to_screen(port)) else {
            panic!("port was not hit")
        };
        assert_eq!(held.input.as_deref(), Some("second"));
    }

    #[test]
    fn only_a_viewer_in_the_viewport_is_eligible_for_a_frame() {
        let view = Viewport::default();
        let size = Point(176.0, 100.0);
        let mut item = Item::new("source", "Source", Point(0.0, 60.0));
        item.image = true;
        assert!(!item.viewer_visible(view, size));
        item.at.1 = 0.0;
        assert!(item.viewer_visible(view, size));
        item.image = false;
        assert!(!item.viewer_visible(view, size));
    }

    #[test]
    fn image_viewer_reserves_space_for_its_ports_without_changing_node_width() {
        let mut item = Item::new("source", "Source", Point::default());
        let old_height = item.height();
        item.image = true;
        item.port("source", None, "", ValueType::Image);
        assert_eq!(item.width(), WIDTH);
        assert_eq!(
            item.height(),
            old_height + item.viewer_space() - ROW + item.port_height()
        );
        assert_eq!(
            item.ports[0].at.1,
            HEADER + item.viewer_space() + item.port_height() / 2.0
        );
    }

    #[test]
    fn zoom_keeps_the_world_point_under_the_cursor() {
        let mut view = Viewport::default();
        let at = Point(160.0, 90.0);
        let before = view.to_canvas(at);
        view.zoom(at, 1.25);
        let after = view.to_canvas(at);
        assert!((before.0 - after.0).abs() < 0.001 && (before.1 - after.1).abs() < 0.001);
    }
}
