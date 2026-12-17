//! The network of a server as a block diagram: the internet, the interfaces, the server, the
//! networks of Docker and the containers, joined by lines on which dots run — the denser and
//! faster, the more traffic; the line is thicker the same way. A click on a block shows its
//! numbers and its graph.
use super::*;
use crate::monitor::{LinkRate, rate};
use gpui::{Animation, AnimationExt as _, PathBuilder, canvas, point, relative};

const NODE_W: f32 = 148.;
const NODE_H: f32 = 50.;
const ROW: f32 = 66.;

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

/// Where the middle of a column stands across the width.
const COLUMNS: [f32; 5] = [0.085, 0.29, 0.50, 0.71, 0.915];

/// The blocks and the lines between them, from the last reading.
fn layout(links: &[LinkRate], server_name: &str) -> (Vec<Node>, Vec<Edge>) {
    let mut nodes: Vec<Node> = Vec::new();
    let mut edges = Vec::new();
    let physical: Vec<&LinkRate> = links
        .iter()
        .filter(|l| l.kind == "physical" || l.kind == "virtual")
        .collect();
    let containers: Vec<&LinkRate> = links.iter().filter(|l| l.kind == "container").collect();
    let sum = |v: &[&LinkRate]| {
        v.iter()
            .fold((0.0, 0.0), |a, l| (a.0 + l.rx, a.1 + l.tx))
    };
    let (irx, itx) = sum(
        &physical
            .iter()
            .copied()
            .filter(|l| l.kind == "physical")
            .collect::<Vec<_>>(),
    );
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
            edges.push(Edge { from: 0, to: at, fwd: l.rx, back: l.tx });
        }
        edges.push(Edge { from: at, to: server, fwd: l.rx, back: l.tx });
    }
    // The networks of Docker, each with the containers on it.
    let mut networks: Vec<&str> = containers.iter().map(|c| c.network.as_str()).collect();
    networks.sort_unstable();
    networks.dedup();
    let mut ctr_row = 0;
    for (net_row, network) in networks.iter().enumerate() {
        let members: Vec<&&LinkRate> = containers.iter().filter(|c| c.network == *network).collect();
        let (nrx, ntx) = members.iter().fold((0.0, 0.0), |a, c| (a.0 + c.rx, a.1 + c.tx));
        let hub = if *network == "host" {
            // On the host network a container shares the server's own interfaces.
            server
        } else {
            nodes.push(Node {
                key: format!("net:{network}"),
                label: if network.is_empty() { "bridge".into() } else { (*network).to_owned() },
                note: "docker".into(),
                col: 3,
                row: net_row,
                rx: nrx,
                tx: ntx,
                up: true,
            });
            let at = nodes.len() - 1;
            edges.push(Edge { from: server, to: at, fwd: nrx, back: ntx });
            at
        };
        for c in members {
            nodes.push(Node {
                key: c.name.clone(),
                label: c.name.clone(),
                note: c.network.clone(),
                col: 4,
                row: ctr_row,
                rx: c.rx,
                tx: c.tx,
                up: true,
            });
            ctr_row += 1;
            let at = nodes.len() - 1;
            edges.push(Edge { from: hub, to: at, fwd: c.rx, back: c.tx });
        }
    }
    (nodes, edges)
}

/// Where the middle of a block is, from the top of the picture: columns are centred.
fn centres(nodes: &[Node]) -> (Vec<f32>, f32) {
    let mut count = [0usize; 5];
    for n in nodes {
        count[n.col] = count[n.col].max(n.row + 1);
    }
    let tallest = count.iter().copied().max().unwrap_or(1).max(1);
    let height = tallest as f32 * ROW + 20.;
    let ys = nodes
        .iter()
        .map(|n| {
            let m = count[n.col] as f32;
            height / 2. + (n.row as f32 - (m - 1.) / 2.) * ROW
        })
        .collect();
    (ys, height)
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

fn stroke(a: gpui::Point<gpui::Pixels>, b: gpui::Point<gpui::Pixels>, width: f32, color: gpui::Hsla, window: &mut gpui::Window) {
    let mut p = PathBuilder::stroke(px(width));
    p.move_to(a);
    p.line_to(b);
    if let Ok(path) = p.build() {
        window.paint_path(path, color);
    }
}

impl Twc {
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
        let (nodes, edges) = layout(&series.links, &name);
        let (ys, height) = centres(&nodes);
        let selected = self
            .net_sel
            .get(&id)
            .filter(|k| nodes.iter().any(|n| &n.key == *k))
            .cloned()
            .unwrap_or_else(|| "server".into());
        let animate = !self.monitor_paused;

        // The blocks.
        let mut stage = div().relative().w_full().h(px(height));
        for (i, n) in nodes.iter().enumerate() {
            let on = n.key == selected;
            let key = n.key.clone();
            let kind_color = if n.up { theme.foreground } else { theme.muted_foreground };
            stage = stage.child(
                div()
                    .id(SharedString::from(format!("nm-{id}-{}", n.key)))
                    .absolute()
                    .left(relative(COLUMNS[n.col]))
                    .ml(px(-NODE_W / 2.))
                    .top(px(ys[i] - NODE_H / 2.))
                    .w(px(NODE_W))
                    .h(px(NODE_H))
                    .px_3()
                    .py_1p5()
                    .rounded_lg()
                    .border_1()
                    .border_color(if on { theme.primary } else { theme.border })
                    .bg(if on {
                        theme.primary.opacity(0.14)
                    } else {
                        theme.background
                    })
                    .cursor_pointer()
                    .hover(|d| d.border_color(theme.primary.opacity(0.7)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.net_sel.insert(id, key.clone());
                        cx.notify();
                    }))
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .size(px(6.))
                                    .flex_none()
                                    .rounded_full()
                                    .bg(if n.up { theme.success } else { theme.muted_foreground }),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .text_color(kind_color)
                                    .child(n.label.clone()),
                            ),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("↓ {}  ↑ {}", short(n.rx), short(n.tx))),
                    ),
            );
        }

        // The lines and the dots, painted under the blocks and moving with `t`.
        let (inbound, outbound) = (theme.primary, theme.warning);
        let track = theme.border;
        let picture = {
            let (nodes, edges, ys) = (nodes.clone(), edges.clone(), ys.clone());
            move |t: f32| {
                let (nodes, edges, ys) = (nodes.clone(), edges.clone(), ys.clone());
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let at = |i: usize, right: bool| {
                            let n = &nodes[i];
                            let x = bounds.origin.x
                                + bounds.size.width * COLUMNS[n.col]
                                + px(if right { NODE_W / 2. } else { -NODE_W / 2. });
                            point(x, bounds.origin.y + px(ys[i]))
                        };
                        for e in &edges {
                            let (a, b) = (at(e.from, true), at(e.to, false));
                            stroke(a, b, 1., track, window);
                            for (flow, lane, color, forward) in
                                [(e.fwd, -3.0_f32, inbound, true), (e.back, 3.0, outbound, false)]
                            {
                                let (a, b) = (
                                    point(a.x, a.y + px(lane)),
                                    point(b.x, b.y + px(lane)),
                                );
                                let n = dots(flow);
                                if n == 0 {
                                    continue;
                                }
                                stroke(a, b, width_for(flow), color.opacity(0.35), window);
                                for k in 0..n {
                                    let mut u = (t + k as f32 / n as f32).fract();
                                    if !forward {
                                        u = 1. - u;
                                    }
                                    let c = point(a.x + (b.x - a.x) * u, a.y + (b.y - a.y) * u);
                                    circle(c, 2.6, color, window);
                                }
                            }
                        }
                    },
                )
                .absolute()
                .size_full()
            }
        };
        let stage = if animate {
            stage
                .with_animation(
                    SharedString::from(format!("nm-anim-{id}")),
                    Animation::new(Duration::from_millis(2800)).repeat(),
                    move |d, t| d.child(picture(t)),
                )
                .into_any_element()
        } else {
            stage.child(picture(0.)).into_any_element()
        };

        let mut body = vec![
            ui::muted(cx, self.tr("nmNote")).into_any_element(),
            h_flex()
                .gap_4()
                .items_center()
                .text_xs()
                .child(legend(inbound, self.tr("nmIn")))
                .child(legend(outbound, self.tr("nmOut")))
                .into_any_element(),
            stage,
        ];

        // The numbers and the graph of the chosen block.
        if let Some(n) = nodes.iter().find(|n| n.key == selected) {
            let series = self.series.get(&id)?;
            let total = |key: &str| -> Option<(u64, u64)> {
                series
                    .links
                    .iter()
                    .find(|l| l.name == key)
                    .map(|l| (l.rx_total, l.tx_total))
            };
            let mut facts = ui::row()
                .child(ui::chip(inbound, format!("↓ {}", rate(n.rx))))
                .child(ui::chip(outbound, format!("↑ {}", rate(n.tx))));
            if let Some((r, t)) = total(&n.key) {
                facts = facts.child(ui::muted(
                    cx,
                    self.trf("nmTotals", &[("rx", human(r)), ("tx", human(t))]),
                ));
            }
            body.push(ui::divider(cx).into_any_element());
            body.push(
                ui::row()
                    .child(div().text_sm().font_weight(gpui::FontWeight::MEDIUM).child(n.label.clone()))
                    .child(ui::muted(cx, n.note.clone()))
                    .into_any_element(),
            );
            body.push(facts.into_any_element());
            let history: Vec<(f64, f64)> = if n.key == "server" || n.key == "internet" {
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
            };
            if history.len() > 1 {
                let data: Vec<(usize, f64, f64)> = history
                    .iter()
                    .enumerate()
                    .map(|(i, (r, t))| (i, *r, *t))
                    .collect();
                body.push(duo_chart(
                    data,
                    "g-netmap",
                    (inbound, outbound),
                    (self.tr("nmIn"), self.tr("nmOut")),
                ));
            }
        }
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
        for k in ["internet", "server", "eth0", "wg0", "net:bridge", "net:appnet", "web", "db", "proxy"] {
            assert!(keys.contains(&k), "{k}");
        }
        // No block of a host-network "net:host".
        assert!(!keys.contains(&"net:host"));
        // The internet reaches eth0 but not the tunnel.
        let idx = |k: &str| keys.iter().position(|x| *x == k).unwrap();
        assert!(edges.iter().any(|e| e.from == 0 && e.to == idx("eth0")));
        assert!(!edges.iter().any(|e| e.from == 0 && e.to == idx("wg0")));
        // A container on the host network hangs on the server itself.
        assert!(edges.iter().any(|e| e.from == idx("server") && e.to == idx("proxy")));
        let (ys, height) = centres(&nodes);
        assert_eq!(ys.len(), nodes.len());
        assert!(height >= ROW);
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
