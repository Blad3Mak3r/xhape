//! Geometry and hit testing for the native graph canvas.

use xhape_project::graph::{Patch, ScopeView, ValueType, ViewEnd};

const WIDTH: f32 = 156.0;
const HEADER: f32 = 28.0;
const ROW: f32 = 19.0;
const THUMBNAIL: f32 = 66.0;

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
            offset: Point(24.0, 24.0),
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
        self.scale = (self.scale * amount).clamp(0.35, 2.5);
        self.offset = Point(at.0 - anchor.0 * self.scale, at.1 - anchor.1 * self.scale);
    }

    pub fn fit(&mut self, items: &[Item], Point(width, height): Point) {
        let Some(first) = items.first() else {
            *self = Self::default();
            return;
        };
        let (mut left, mut top) = (first.at.0, first.at.1);
        let (mut right, mut bottom) = (left + WIDTH, top + first.height());
        for item in items {
            left = left.min(item.at.0);
            top = top.min(item.at.1);
            right = right.max(item.at.0 + WIDTH);
            bottom = bottom.max(item.at.1 + item.height());
        }
        self.scale = ((width - 48.0) / (right - left))
            .min((height - 48.0) / (bottom - top))
            .clamp(0.35, 1.5);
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
}

impl Item {
    pub fn width(&self) -> f32 {
        WIDTH
    }

    pub fn height(&self) -> f32 {
        self.ports
            .iter()
            .map(|port| port.at.1 + ROW / 2.0)
            .fold(HEADER + ROW, f32::max)
            + if self.image { THUMBNAIL } else { 0.0 }
    }

    fn port(&mut self, node: &str, input: Option<&str>, label: &str, ty: ValueType) {
        let index = self
            .ports
            .iter()
            .filter(|port| port.input.is_some() == input.is_some())
            .count();
        let x = if input.is_some() { 0.0 } else { WIDTH };
        self.ports.push(Port {
            node: node.into(),
            input: input.map(str::to_owned),
            label: label.into(),
            image: ty == ValueType::Image,
            at: Point(x, HEADER + ROW * (index as f32 + 0.5)),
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
            for input in spec.inputs {
                if node.kind != xhape_project::graph::NodeKind::Media
                    || !matches!(input.name, "speed" | "offset")
                {
                    item.port(&node.id, Some(input.name), input.name, input.ty);
                }
            }
            item.port(&node.id, None, "", spec.output);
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
            for port in group.inputs.iter().chain(&group.outputs) {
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
                Point(left - WIDTH - 64.0, top + index as f32 * 64.0),
            );
            item.selectable = false;
            item.port(&inlet.source, None, "", inlet.ty);
            canvas.items.push(item);
        }
        for (index, outlet) in scope.outlets.iter().enumerate() {
            let mut item = Item::new(
                &outlet.id,
                "",
                Point(right + 64.0, top + index as f32 * 64.0),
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
            if let Some(port) = item.ports.iter().find(|port| {
                (dx - port.at.0).abs() <= radius
                    && (dy - port.at.1).abs() <= radius
                    && port.input.as_deref() != Some("")
            }) {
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

fn bend(x: f32, tx: f32) -> f32 {
    ((tx - x).abs() * 0.45).max(28.0)
}

#[cfg(test)]
mod tests {
    use super::*;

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

pub fn kind_key(kind: xhape_project::graph::NodeKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}
