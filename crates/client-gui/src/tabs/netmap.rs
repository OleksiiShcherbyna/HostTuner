//! The network of a server as a block diagram: the internet, the interfaces, the server, the
//! networks of Docker and the containers, joined by lines on which dots run — the denser and
//! faster, the more traffic; the line is thicker the same way. A click on a block shows its
//! numbers and its graph.
use super::*;
use crate::monitor::{LinkRate, rate};
use gpui::{
    Animation, AnimationExt as _, Bounds, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PathBuilder, Pixels, ScrollEvent, canvas, point,
};
use std::{cell::Cell, collections::HashMap, rc::Rc};

const NODE_W: f32 = 148.;
const NODE_H: f32 = 50.;
const ROW: f32 = 66.;
/// How far apart the columns stand, and how many containers make one stack.
const COLUMN: f32 = 230.;
const STACK: usize = 8;
const VIEW_H: f32 = 460.;

/// What the pointer is doing with the picture.
enum Drag {
    Pan {
        last: (f32, f32),
        moved: f32,
    },
    Node {
        key: String,
        last: (f32, f32),
        moved: f32,
    },
}

/// How one server's picture is seen: the zoom, the shift, the blocks that were moved by hand
/// and the block whose window is open.
pub struct NetView {
    /// Until the first touch the picture is scaled to show everything.
    fit: bool,
    zoom: f32,
    pan: (f32, f32),
    fitted: (f32, (f32, f32)),
    /// Centres of blocks moved by hand, in the picture's own units.
    pos: HashMap<String, (f32, f32)>,
    homes: HashMap<String, (f32, f32)>,
    drag: Option<Drag>,
    popup: Option<String>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl Default for NetView {
    fn default() -> Self {
        NetView {
            fit: true,
            zoom: 1.,
            pan: (0., 0.),
            fitted: (1., (0., 0.)),
            pos: HashMap::new(),
            homes: HashMap::new(),
            drag: None,
            popup: None,
            bounds: Rc::new(Cell::new(Bounds::default())),
        }
    }
}

impl NetView {
    /// The first touch fixes the scaled view, so that it can be moved from there.
    fn freeze(&mut self) {
        if self.fit {
            (self.zoom, self.pan) = self.fitted;
            self.fit = false;
        }
    }

    /// Opens the window of a block (for the pictures).
    #[cfg(feature = "shots")]
    pub(crate) fn open(&mut self, key: &str) {
        self.popup = Some(key.to_owned());
    }

    fn size(&self) -> (f32, f32) {
        let b = self.bounds.get();
        let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
        (
            if w > 100. { w } else { 900. },
            if h > 100. { h } else { VIEW_H },
        )
    }

    /// Zoom by `factor` about the point `at` of the picture window.
    fn zoom_at(&mut self, at: (f32, f32), factor: f32) {
        self.freeze();
        let z = (self.zoom * factor).clamp(0.12, 3.0);
        let world = (
            (at.0 - self.pan.0) / self.zoom,
            (at.1 - self.pan.1) / self.zoom,
        );
        self.pan = (at.0 - world.0 * z, at.1 - world.1 * z);
        self.zoom = z;
    }
}

#[derive(Clone)]
struct Node {
    key: String,
    label: String,
    note: String,
    /// Column 0..=4 and its place among those of the column.
    col: usize,
    row: usize,
    rx: f64,
    tx: f64,
    up: bool,
}

/// A line between two blocks: what flows to the right and what flows back.
#[derive(Clone)]
struct Edge {
    from: usize,
    to: usize,
    fwd: f64,
    back: f64,
}

/// The blocks and the lines between them, from the last reading.
fn layout(links: &[LinkRate], server_name: &str) -> (Vec<Node>, Vec<Edge>) {
    let mut nodes: Vec<Node> = Vec::new();
    let mut edges = Vec::new();
    let physical: Vec<&LinkRate> = links
        .iter()
        .filter(|l| l.kind == "physical" || l.kind == "virtual")
        .collect();
    let containers: Vec<&LinkRate> = links.iter().filter(|l| l.kind == "container").collect();
    let sum = |v: &[&LinkRate]| v.iter().fold((0.0, 0.0), |a, l| (a.0 + l.rx, a.1 + l.tx));
    let (irx, itx) = sum(&physical
        .iter()
        .copied()
        .filter(|l| l.kind == "physical")
        .collect::<Vec<_>>());
    nodes.push(Node {
        key: "internet".into(),
        label: "Internet".into(),
        note: String::new(),
        col: 0,
        row: 0,
        rx: irx,
        tx: itx,
        up: true,
    });
    let server = {
        let (r, t) = (irx, itx);
        nodes.push(Node {
            key: "server".into(),
            label: server_name.to_owned(),
            note: String::new(),
            col: 2,
            row: 0,
            rx: r,
            tx: t,
            up: true,
        });
        nodes.len() - 1
    };
    for (row, l) in physical.iter().enumerate() {
        nodes.push(Node {
            key: l.name.clone(),
            label: l.name.clone(),
            note: l.kind.clone(),
            col: 1,
            row,
            rx: l.rx,
            tx: l.tx,
            up: l.up,
        });
        let at = nodes.len() - 1;
        // Only a real interface reaches the internet; a tunnel or the like hangs on the server.
        if l.kind == "physical" {
            edges.push(Edge {
                from: 0,
                to: at,
                fwd: l.rx,
                back: l.tx,
            });
        }
        edges.push(Edge {
            from: at,
            to: server,
            fwd: l.rx,
            back: l.tx,
        });
    }
    // The networks of Docker, each with the containers on it. The default one is "bridge"
    // whichever way it is named, so that it is one block.
    let primary = |c: &LinkRate| -> String {
        match c.network.as_str() {
            "" | "default" => "bridge".to_owned(),
            other => other.to_owned(),
        }
    };
    let mut networks: Vec<String> = containers
        .iter()
        .flat_map(|c| std::iter::once(primary(c)).chain(c.networks.iter().map(|(n, _)| n.clone())))
        .collect();
    networks.sort_unstable();
    networks.dedup();
    let mut ctr_row = 0;
    for (net_row, network) in networks.iter().enumerate() {
        let members: Vec<&&LinkRate> = containers
            .iter()
            .filter(|c| primary(c) == *network)
            .collect();
        let (nrx, ntx) = members
            .iter()
            .fold((0.0, 0.0), |a, c| (a.0 + c.rx, a.1 + c.tx));
        let hub = if network == "host" {
            // On the host network a container shares the server's own interfaces.
            server
        } else {
            nodes.push(Node {
                key: format!("net:{network}"),
                label: network.clone(),
                note: "docker".into(),
                col: 3,
                row: net_row,
                rx: nrx,
                tx: ntx,
                up: true,
            });
            let at = nodes.len() - 1;
            edges.push(Edge {
                from: server,
                to: at,
                fwd: nrx,
                back: ntx,
            });
            at
        };
        for c in members {
            nodes.push(Node {
                key: c.name.clone(),
                label: c.name.clone(),
                note: network.clone(),
                col: 4,
                row: ctr_row,
                rx: c.rx,
                tx: c.tx,
                up: true,
            });
            ctr_row += 1;
            let at = nodes.len() - 1;
            edges.push(Edge {
                from: hub,
                to: at,
                fwd: c.rx,
                back: c.tx,
            });
        }
    }
    // A container that is on several networks is joined to each of them.
    for c in &containers {
        let Some(at) = nodes.iter().position(|n| n.key == c.name) else {
            continue;
        };
        for (other, _) in &c.networks {
            if *other != primary(c)
                && let Some(h) = nodes.iter().position(|n| n.key == format!("net:{other}"))
            {
                edges.push(Edge {
                    from: h,
                    to: at,
                    fwd: 0.,
                    back: 0.,
                });
            }
        }
    }
    (nodes, edges)
}

/// Where each block stands at first, by its middle: columns left to right, a long column of
/// containers broken into stacks of eight.
fn homes(nodes: &[Node]) -> Vec<(f32, f32)> {
    let mut count = [0usize; 5];
    for n in nodes {
        count[n.col] = count[n.col].max(n.row + 1);
    }
    nodes
        .iter()
        .map(|n| {
            let (stack, row, rows) = if n.col == 4 {
                let stack = n.row / STACK;
                (stack, n.row % STACK, (count[4] - stack * STACK).min(STACK))
            } else {
                (0, n.row, count[n.col])
            };
            let x = n.col as f32 * COLUMN + stack as f32 * (NODE_W + 24.);
            let y = (row as f32 - (rows as f32 - 1.) / 2.) * ROW;
            (x, y)
        })
        .collect()
}

/// Dots on a line for a speed: none when quiet, up to eight when busy.
fn dots(bytes_per_second: f64) -> usize {
    if bytes_per_second < 64. {
        0
    } else {
        ((bytes_per_second / 512.).log2().ceil().max(1.) as usize).min(8)
    }
}

fn width_for(bytes_per_second: f64) -> f32 {
    (1.0 + (1.0 + bytes_per_second / 1024.).log10() as f32).min(4.5)
}

fn circle(c: gpui::Point<gpui::Pixels>, r: f32, color: gpui::Hsla, window: &mut gpui::Window) {
    let mut p = PathBuilder::fill();
    for i in 0..12 {
        let a = i as f32 / 12. * std::f32::consts::TAU;
        let pt = point(c.x + px(r * a.cos()), c.y + px(r * a.sin()));
        if i == 0 {
            p.move_to(pt);
        } else {
            p.line_to(pt);
        }
    }
    p.close();
    if let Ok(path) = p.build() {
        window.paint_path(path, color);
    }
}

fn stroke(
    a: gpui::Point<gpui::Pixels>,
    b: gpui::Point<gpui::Pixels>,
    width: f32,
    color: gpui::Hsla,
    window: &mut gpui::Window,
) {
    let mut p = PathBuilder::stroke(px(width));
    p.move_to(a);
    p.line_to(b);
    if let Ok(path) = p.build() {
        window.paint_path(path, color);
    }
}

/// The graph of a block: what it received and sent a second, the last readings.
fn history(series: &crate::monitor::Series, n: &Node) -> Vec<(f64, f64)> {
    if n.key == "server" || n.key == "internet" {
        series.points.iter().map(|p| (p.rx, p.tx)).collect()
    } else if let Some(h) = series.link_history.get(&n.key) {
        h.iter().copied().collect()
    } else if let Some(network) = n.key.strip_prefix("net:") {
        // A network is the sum of its containers.
        let members: Vec<&LinkRate> = series
            .links
            .iter()
            .filter(|l| l.kind == "container" && l.network == network)
            .collect();
        let len = members
            .iter()
            .filter_map(|m| series.link_history.get(&m.name).map(|h| h.len()))
            .max()
            .unwrap_or(0);
        (0..len)
            .map(|i| {
                members.iter().fold((0., 0.), |a, m| {
                    let h = series.link_history.get(&m.name);
                    let at = h.and_then(|h| h.len().checked_sub(len - i).and_then(|k| h.get(k)));
                    let (r, t) = at.copied().unwrap_or((0., 0.));
                    (a.0 + r, a.1 + t)
                })
            })
            .collect()
    } else {
        Vec::new()
    }
}

impl Twc {
    /// The button came up: a block that was not moved is a click on it, the empty ground is
    /// a click that closes the window.
    fn net_release(&mut self, id: u64, cx: &mut Context<Self>) {
        let v = self.net_view.entry(id).or_default();
        match v.drag.take() {
            Some(Drag::Node { key, moved, .. }) if moved < 4. => v.popup = Some(key),
            Some(Drag::Pan { moved, .. }) if moved < 4. => v.popup = None,
            _ => {}
        }
        cx.notify();
    }

    /// A round button over the picture.
    fn net_button(
        &self,
        id: u64,
        key: &'static str,
        icon: &'static str,
        tip: String,
        cx: &mut Context<Self>,
        act: impl Fn(&mut NetView) + 'static,
    ) -> AnyElement {
        ui::pill(SharedString::from(format!("nm-{key}-{id}")))
            .ghost()
            .small()
            .icon(ui::icon(icon, 15., cx.theme().foreground))
            .tooltip(tip)
            .on_click(cx.listener(move |this, _, _, cx| {
                act(this.net_view.entry(id).or_default());
                cx.notify();
            }))
            .into_any_element()
    }

    pub(crate) fn net_map_card(&mut self, id: u64, cx: &mut Context<Self>) -> Option<AnyElement> {
        let series = self.series.get(&id)?;
        if series.links.is_empty() {
            return Some(
                ui::card(
                    cx,
                    Some(self.tr("nmTitle")),
                    vec![ui::muted(cx, self.tr("nmWaiting")).into_any_element()],
                )
                .into_any_element(),
            );
        }
        let theme = cx.theme().clone();
        let name = self.m.name(id);
        #[cfg(feature = "shots")]
        let links = crate::shots::demo_links(&series.links);
        #[cfg(not(feature = "shots"))]
        let links = series.links.clone();
        let (nodes, edges) = layout(&links, &name);
        let home = homes(&nodes);
        let (zoom, pan, popup, centres, bounds_cell, dragging) = {
            let view = self.net_view.entry(id).or_default();
            view.homes = nodes
                .iter()
                .zip(&home)
                .map(|(n, h)| (n.key.clone(), *h))
                .collect();
            if view
                .popup
                .as_ref()
                .is_some_and(|k| !nodes.iter().any(|n| &n.key == k))
            {
                view.popup = None;
            }
            let centres: Vec<(f32, f32)> = nodes
                .iter()
                .zip(&home)
                .map(|(n, h)| view.pos.get(&n.key).copied().unwrap_or(*h))
                .collect();
            let (vw, vh) = view.size();
            // With a window open the picture is fitted into what it leaves free.
            let vw = if view.popup.is_some() {
                (vw - 360.).max(300.)
            } else {
                vw
            };
            let (mut x0, mut x1, mut y0, mut y1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
            for c in &centres {
                x0 = x0.min(c.0 - NODE_W / 2.);
                x1 = x1.max(c.0 + NODE_W / 2.);
                y0 = y0.min(c.1 - NODE_H / 2.);
                y1 = y1.max(c.1 + NODE_H / 2.);
            }
            let fz = ((vw - 48.) / (x1 - x0))
                .min((vh - 48.) / (y1 - y0))
                .clamp(0.12, 1.2);
            let fp = (vw / 2. - fz * (x0 + x1) / 2., vh / 2. - fz * (y0 + y1) / 2.);
            view.fitted = (fz, fp);
            let (zoom, pan) = if view.fit {
                (fz, fp)
            } else {
                (view.zoom, view.pan)
            };
            (
                zoom,
                pan,
                view.popup.clone(),
                centres,
                view.bounds.clone(),
                view.drag.is_some(),
            )
        };
        let (inbound, outbound) = (theme.primary, theme.warning);
        let animate = !self.monitor_paused && !dragging && !self.prefs.still_map;

        // The blocks.
        let mut stage = div()
            .id(("nm-stage", id))
            .relative()
            .w_full()
            .h(px(VIEW_H))
            .overflow_hidden()
            .rounded_xl()
            .border_1()
            .border_color(theme.border.opacity(0.6))
            .bg(theme.background)
            .child(
                canvas(move |b, _, _| bounds_cell.set(b), |_, _, _, _| ())
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    let v = this.net_view.entry(id).or_default();
                    v.freeze();
                    v.drag = Some(Drag::Pan {
                        last: (f32::from(e.position.x), f32::from(e.position.y)),
                        moved: 0.,
                    });
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                let v = this.net_view.entry(id).or_default();
                if v.drag.is_none() {
                    return;
                }
                if e.pressed_button != Some(MouseButton::Left) {
                    v.drag = None;
                    cx.notify();
                    return;
                }
                let now = (f32::from(e.position.x), f32::from(e.position.y));
                let zoom = v.zoom;
                match v.drag.take() {
                    Some(Drag::Pan { last, moved }) => {
                        let d = (now.0 - last.0, now.1 - last.1);
                        v.pan = (v.pan.0 + d.0, v.pan.1 + d.1);
                        v.drag = Some(Drag::Pan {
                            last: now,
                            moved: moved + d.0.abs() + d.1.abs(),
                        });
                    }
                    Some(Drag::Node { key, last, moved }) => {
                        let d = (now.0 - last.0, now.1 - last.1);
                        let at = v.homes.get(&key).copied().unwrap_or((0., 0.));
                        let p = v.pos.entry(key.clone()).or_insert(at);
                        *p = (p.0 + d.0 / zoom, p.1 + d.1 / zoom);
                        v.drag = Some(Drag::Node {
                            key,
                            last: now,
                            moved: moved + d.0.abs() + d.1.abs(),
                        });
                    }
                    None => {}
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseUpEvent, _, cx| this.net_release(id, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseUpEvent, _, cx| this.net_release(id, cx)),
            )
            .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                let v = this.net_view.entry(id).or_default();
                let origin = v.bounds.get().origin;
                let at = (
                    f32::from(e.position.x - origin.x),
                    f32::from(e.position.y - origin.y),
                );
                let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
                v.zoom_at(at, (dy * 0.0025).exp());
                cx.notify();
            }));

        // The lines and the dots, under the blocks and moving with `t`.
        let hot = popup
            .as_ref()
            .and_then(|k| nodes.iter().position(|n| &n.key == k));
        let track = theme.border;
        // What belongs together with the chosen block: what it is joined to, the others on the
        // same networks and the rest of its Compose project.
        let related: Option<std::collections::HashSet<usize>> = hot.map(|h| {
            let mut set = std::collections::HashSet::from([h]);
            let mut near = Vec::new();
            for e in &edges {
                if e.from == h {
                    near.push(e.to);
                } else if e.to == h {
                    near.push(e.from);
                }
            }
            set.extend(near.iter().copied());
            for hub in near.iter().filter(|i| nodes[**i].key.starts_with("net:")) {
                for e in &edges {
                    if e.from == *hub {
                        set.insert(e.to);
                    } else if e.to == *hub {
                        set.insert(e.from);
                    }
                }
            }
            let project = |i: usize| {
                links
                    .iter()
                    .find(|l| l.name == nodes[i].key)
                    .map(|l| l.project.clone())
                    .filter(|p| !p.is_empty())
            };
            if let Some(p) = project(h) {
                for i in 0..nodes.len() {
                    if project(i).as_deref() == Some(p.as_str()) {
                        set.insert(i);
                    }
                }
            }
            set
        });
        let picture = {
            let (edges, centres, related) = (edges.clone(), centres.clone(), related.clone());
            move |t: f32| {
                let (edges, centres, related) = (edges.clone(), centres.clone(), related.clone());
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let at = |i: usize| {
                            point(
                                bounds.origin.x + px(pan.0 + centres[i].0 * zoom),
                                bounds.origin.y + px(pan.1 + centres[i].1 * zoom),
                            )
                        };
                        for e in &edges {
                            let (a, b) = (at(e.from), at(e.to));
                            let touches = hot.is_some_and(|h| h == e.from || h == e.to);
                            let lit = related
                                .as_ref()
                                .is_none_or(|r| r.contains(&e.from) && r.contains(&e.to));
                            let fade = if lit { 1. } else { 0.18 };
                            stroke(
                                a,
                                b,
                                if touches { 1.6 } else { 1. },
                                if touches {
                                    track.opacity(1.)
                                } else {
                                    track.opacity(0.7 * fade)
                                },
                                window,
                            );
                            let (dx, dy) = (f32::from(b.x - a.x), f32::from(b.y - a.y));
                            let len = (dx * dx + dy * dy).sqrt().max(1.);
                            let (nx, ny) = (-dy / len, dx / len);
                            for (flow, lane, color, forward) in [
                                (e.fwd, -3.0_f32, inbound, true),
                                (e.back, 3.0, outbound, false),
                            ] {
                                let n = dots(flow);
                                if n == 0 {
                                    continue;
                                }
                                let off = point(px(nx * lane * zoom), px(ny * lane * zoom));
                                let (a, b) = (a + off, b + off);
                                stroke(
                                    a,
                                    b,
                                    width_for(flow) * zoom.clamp(0.6, 1.4),
                                    color.opacity(if touches { 0.55 } else { 0.32 * fade }),
                                    window,
                                );
                                for k in 0..n {
                                    let mut u = (t + k as f32 / n as f32).fract();
                                    if !forward {
                                        u = 1. - u;
                                    }
                                    let c = point(a.x + (b.x - a.x) * u, a.y + (b.y - a.y) * u);
                                    circle(
                                        c,
                                        2.6 * zoom.clamp(0.6, 1.4),
                                        color.opacity(fade.max(0.25)),
                                        window,
                                    );
                                }
                            }
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full()
            }
        };
        let lines = div().absolute().top_0().left_0().size_full();
        stage = if animate {
            stage.child(lines.with_animation(
                SharedString::from(format!("nm-anim-{id}")),
                Animation::new(Duration::from_millis(2800)).repeat(),
                move |d, t| d.child(picture(t)),
            ))
        } else {
            stage.child(lines.child(picture(0.)))
        };
        for (i, n) in nodes.iter().enumerate() {
            let on = popup.as_deref() == Some(n.key.as_str());
            let kin = !on && related.as_ref().is_some_and(|r| r.contains(&i));
            let dim = related.as_ref().is_some_and(|r| !r.contains(&i));
            let key = n.key.clone();
            let (cxp, cyp) = centres[i];
            let (w, h) = (NODE_W * zoom, NODE_H * zoom);
            let (left, top) = (pan.0 + cxp * zoom - w / 2., pan.1 + cyp * zoom - h / 2.);
            let title = (12.5_f32 * zoom).clamp(7., 22.);
            let small = (10.5_f32 * zoom).clamp(6., 18.);
            let text_on = zoom >= 0.34;
            stage = stage.child(
                div()
                    .id(SharedString::from(format!("nm-{id}-{}", n.key)))
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(w))
                    .h(px(h))
                    .px(px(10. * zoom))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .overflow_hidden()
                    .rounded(px(12. * zoom))
                    .border_1()
                    .when(dim, |d| d.opacity(0.3))
                    .border_color(if on {
                        theme.primary
                    } else if kin {
                        theme.primary.opacity(0.6)
                    } else {
                        theme.border
                    })
                    .bg(if on {
                        theme.primary.opacity(0.14).blend(theme.background)
                    } else {
                        theme.sidebar
                    })
                    .cursor_pointer()
                    .hover(|d| d.border_color(theme.primary.opacity(0.7)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            let v = this.net_view.entry(id).or_default();
                            v.freeze();
                            v.drag = Some(Drag::Node {
                                key: key.clone(),
                                last: (f32::from(e.position.x), f32::from(e.position.y)),
                                moved: 0.,
                            });
                            cx.notify();
                        }),
                    )
                    .when(text_on, |d| {
                        d.child(
                            h_flex()
                                .gap(px(6. * zoom))
                                .items_center()
                                .child(
                                    div()
                                        .size(px((6.0_f32 * zoom).max(4.)))
                                        .flex_none()
                                        .rounded_full()
                                        .bg(if n.up {
                                            theme.success
                                        } else {
                                            theme.muted_foreground
                                        }),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(title))
                                        .text_color(if n.up {
                                            theme.foreground
                                        } else {
                                            theme.muted_foreground
                                        })
                                        .child(n.label.clone()),
                                ),
                        )
                        .when(zoom >= 0.5, |d| {
                            d.child(
                                div()
                                    .truncate()
                                    .text_size(px(small))
                                    .text_color(theme.muted_foreground)
                                    .child(format!("↓ {}  ↑ {}", short(n.rx), short(n.tx))),
                            )
                        })
                    })
                    .when(!text_on, |d| {
                        d.items_center().child(
                            div()
                                .size(px((10.0_f32 * zoom).max(5.)))
                                .rounded_full()
                                .bg(if n.up {
                                    theme.success
                                } else {
                                    theme.muted_foreground
                                }),
                        )
                    }),
            );
        }

        // Zoom and the way back, over the corner.
        let controls = h_flex()
            .absolute()
            .left(px(12.))
            .bottom(px(12.))
            .gap_1()
            .p_1()
            .rounded_full()
            .border_1()
            .border_color(theme.border.opacity(0.6))
            .bg(theme.sidebar)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                self.net_button(id, "in", "plus", self.tr("nmZoomIn"), cx, |v| {
                    let (w, h) = v.size();
                    v.zoom_at((w / 2., h / 2.), 1.3);
                }),
            )
            .child(
                self.net_button(id, "out", "minus", self.tr("nmZoomOut"), cx, |v| {
                    let (w, h) = v.size();
                    v.zoom_at((w / 2., h / 2.), 1. / 1.3);
                }),
            )
            .child(
                self.net_button(id, "fit", "maximize", self.tr("nmFit"), cx, |v| {
                    v.fit = true
                }),
            )
            .child(
                self.net_button(id, "reset", "rotate-ccw", self.tr("nmReset"), cx, |v| {
                    v.pos.clear();
                    v.fit = true;
                }),
            );
        stage = stage.child(controls);

        // The window of a block: its numbers, who it is joined to and its graph.
        if let Some(n) = popup
            .as_ref()
            .and_then(|k| nodes.iter().find(|n| &n.key == k))
        {
            let at = nodes.iter().position(|m| m.key == n.key).unwrap_or(0);
            let joined: Vec<(String, String)> = edges
                .iter()
                .filter_map(|e| {
                    let other = if e.from == at {
                        e.to
                    } else if e.to == at {
                        e.from
                    } else {
                        return None;
                    };
                    Some((nodes[other].key.clone(), nodes[other].label.clone()))
                })
                .collect();
            let facts = links.iter().find(|l| l.name == n.key);
            let totals = links
                .iter()
                .find(|l| l.name == n.key)
                .map(|l| (l.rx_total, l.tx_total));
            let data: Vec<(usize, f64, f64)> = history(series, n)
                .iter()
                .enumerate()
                .map(|(i, (r, t))| (i, *r, *t))
                .collect();
            let kind = if n.note.is_empty() {
                self.tr("nmKindServer")
            } else {
                n.note.clone()
            };
            let mut card = v_flex()
                .id("nm-popup")
                .max_h(px(VIEW_H - 24.))
                .overflow_y_scroll()
                .absolute()
                .top(px(12.))
                .right(px(12.))
                .w(px(330.))
                .gap_3()
                .p_4()
                .rounded_xl()
                .border_1()
                .border_color(theme.border)
                .bg(theme.sidebar)
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().size(px(8.)).flex_none().rounded_full().bg(if n.up {
                            theme.success
                        } else {
                            theme.muted_foreground
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_base()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(n.label.clone()),
                        )
                        .child(ui::chip(theme.muted_foreground, kind))
                        .child(
                            ui::pill("nm-close")
                                .ghost()
                                .xsmall()
                                .icon(ui::icon("x", 14., theme.muted_foreground))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.net_view.entry(id).or_default().popup = None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(ui::chip(inbound, format!("↓ {}", rate(n.rx))))
                        .child(ui::chip(outbound, format!("↑ {}", rate(n.tx)))),
                );
            if let Some((r, t)) = totals {
                card = card.child(ui::muted(
                    cx,
                    self.trf("nmTotals", &[("rx", human(r)), ("tx", human(t))]),
                ));
            }
            if let Some(l) = facts {
                let since = l.started.get(..16).map(|s| s.replace('T', " ") + " UTC");
                let mut rows: Vec<(String, String)> = Vec::new();
                if !l.image.is_empty() {
                    rows.push((self.tr("nmImage"), l.image.clone()));
                }
                if let Some(since) = since.filter(|_| !l.started.starts_with("0001")) {
                    rows.push((self.tr("nmSince"), since));
                }
                if !l.project.is_empty() {
                    rows.push((self.tr("nmProject"), l.project.clone()));
                }
                if !l.ports.is_empty() {
                    rows.push((self.tr("nmPorts"), l.ports.clone()));
                }
                if !rows.is_empty() {
                    card = card.child(ui::pairs(cx, rows));
                }
                if !l.networks.is_empty() {
                    card = card.child(
                        v_flex()
                            .gap_1p5()
                            .child(ui::label(cx, self.tr("nmAddresses")))
                            .child(
                                h_flex().gap_1p5().flex_wrap().children(
                                    l.networks
                                        .iter()
                                        .filter(|(_, ip)| !ip.is_empty())
                                        .enumerate()
                                        .map(|(k, (net, ip))| {
                                            let copy = ip.clone();
                                            ui::chip_button(
                                                cx,
                                                SharedString::from(format!("nm-ip-{id}-{k}")),
                                                format!("{net} · {ip}"),
                                                self.tr("nmCopy"),
                                                theme.primary,
                                            )
                                            .on_click(
                                                cx.listener(move |this, _, window, cx| {
                                                    cx.write_to_clipboard(
                                                        gpui::ClipboardItem::new_string(
                                                            copy.clone(),
                                                        ),
                                                    );
                                                    this.toast(
                                                        NotificationType::Success,
                                                        format!("{} {copy}", this.tr("nmCopied")),
                                                        window,
                                                        cx,
                                                    );
                                                }),
                                            )
                                        }),
                                ),
                            ),
                    );
                }
            }
            if !joined.is_empty() {
                let shown = joined.len().min(14);
                let more = joined.len() - shown;
                card = card.child(
                    v_flex()
                        .gap_1p5()
                        .child(ui::label(cx, self.tr("nmJoined")))
                        .child(
                            h_flex()
                                .gap_1p5()
                                .flex_wrap()
                                .children(joined.iter().take(shown).enumerate().map(
                                    |(k, (key, label))| {
                                        let key = key.clone();
                                        ui::chip_button(
                                            cx,
                                            SharedString::from(format!("nm-go-{id}-{k}")),
                                            label.clone(),
                                            self.tr("nmOpen"),
                                            theme.foreground,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.net_view.entry(id).or_default().popup =
                                                    Some(key.clone());
                                                cx.notify();
                                            }),
                                        )
                                    },
                                ))
                                .when(more > 0, |d| {
                                    d.child(ui::muted(cx, format!("+{more}")).text_xs())
                                }),
                        ),
                );
            }
            if data.len() > 1 {
                card = card.child(duo_chart(
                    &theme,
                    data,
                    "g-netmap",
                    (inbound, outbound),
                    (self.tr("nmIn"), self.tr("nmOut")),
                ));
            }
            stage = stage.child(card);
        }

        let body = vec![
            ui::muted(cx, self.tr("nmNote")).into_any_element(),
            h_flex()
                .gap_4()
                .items_center()
                .text_xs()
                .child(legend(inbound, self.tr("nmIn")))
                .child(legend(outbound, self.tr("nmOut")))
                .into_any_element(),
            stage.into_any_element(),
        ];
        Some(ui::card(cx, Some(self.tr("nmTitle")), body).into_any_element())
    }
}

fn legend(color: gpui::Hsla, text: String) -> gpui::Div {
    h_flex()
        .gap_1p5()
        .items_center()
        .child(div().size(px(7.)).rounded_full().bg(color))
        .child(text)
}

/// 1536 → "1.5K": short enough for a block.
fn short(bytes_per_second: f64) -> String {
    let units = ["B", "K", "M", "G"];
    let (mut v, mut i) = (bytes_per_second.max(0.), 0);
    while v >= 1024. && i < units.len() - 1 {
        v /= 1024.;
        i += 1;
    }
    if i == 0 {
        format!("{v:.0}{}", units[i])
    } else {
        format!("{v:.1}{}", units[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(name: &str, kind: &str, network: &str, rx: f64, tx: f64) -> LinkRate {
        LinkRate {
            name: name.into(),
            kind: kind.into(),
            network: network.into(),
            up: true,
            rx,
            tx,
            ..LinkRate::default()
        }
    }

    #[test]
    fn the_picture_joins_internet_interfaces_server_networks_and_containers() {
        let links = vec![
            link("eth0", "physical", "", 1000., 500.),
            link("wg0", "virtual", "", 10., 10.),
            link("web", "container", "bridge", 300., 100.),
            link("db", "container", "appnet", 5., 5.),
            link("proxy", "container", "host", 0., 0.),
        ];
        let (nodes, edges) = layout(&links, "srv");
        let keys: Vec<&str> = nodes.iter().map(|n| n.key.as_str()).collect();
        for k in [
            "internet",
            "server",
            "eth0",
            "wg0",
            "net:bridge",
            "net:appnet",
            "web",
            "db",
            "proxy",
        ] {
            assert!(keys.contains(&k), "{k}");
        }
        // No block of a host-network "net:host".
        assert!(!keys.contains(&"net:host"));
        // The internet reaches eth0 but not the tunnel.
        let idx = |k: &str| keys.iter().position(|x| *x == k).unwrap();
        assert!(edges.iter().any(|e| e.from == 0 && e.to == idx("eth0")));
        assert!(!edges.iter().any(|e| e.from == 0 && e.to == idx("wg0")));
        // A container on the host network hangs on the server itself.
        assert!(
            edges
                .iter()
                .any(|e| e.from == idx("server") && e.to == idx("proxy"))
        );
        assert_eq!(homes(&nodes).len(), nodes.len());
    }

    #[test]
    fn dots_and_width_grow_with_speed() {
        assert_eq!(dots(10.), 0);
        assert!(dots(1_000_000.) > dots(2_000.));
        assert!(dots(1e12) <= 8);
        assert!(width_for(1e9) <= 4.5 && width_for(0.) >= 1.);
        assert_eq!(short(1536.), "1.5K");
    }
}
