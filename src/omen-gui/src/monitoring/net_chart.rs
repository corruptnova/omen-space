//! Network history charts for the Monitoring page: download / upload across all
//! physical adapters, and latency to the internet target. Same look as the
//! CPU / GPU charts in `charts.rs` (transparent canvas, theme-coloured guides).

use gtk::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

use crate::i18n;

/// Samples kept: the daemon sends telemetry every 3 s, so 60 ≈ 3 minutes.
pub(super) const NET_HISTORY_LEN: usize = 60;

const RX_COLOR: (f64, f64, f64) = (0.20, 0.72, 0.47);
const TX_COLOR: (f64, f64, f64) = (0.25, 0.55, 0.95);
const PING_COLOR: (f64, f64, f64) = (0.93, 0.62, 0.20);
const LOSS_COLOR: (f64, f64, f64) = (0.88, 0.27, 0.32);

/// A chart line: values (`None` = gap), colour, and whether to fill under it.
type Series<'a> = (&'a Vec<Option<f64>>, (f64, f64, f64), bool);

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(super) struct NetSample {
    pub(super) rx_bps: f64,
    pub(super) tx_bps: f64,
    /// Internet latency; `None` for a lost ping or no measurement yet.
    pub(super) ping_ms: Option<f64>,
    /// The last ping to the internet target got no reply.
    pub(super) ping_lost: bool,
}

pub(super) type NetHistory = Rc<RefCell<Vec<NetSample>>>;

pub(super) fn new_history() -> NetHistory {
    Rc::new(RefCell::new(vec![NetSample::default(); NET_HISTORY_LEN]))
}

/// One history sample from the daemon's network telemetry.
pub(super) fn sample_from(net: &omen_types::NetworkTelemetry) -> NetSample {
    let (rx, tx) = net
        .adapters
        .iter()
        .filter(|a| a.connected)
        .fold((0.0, 0.0), |(r, t), a| (r + a.rx_bps, t + a.tx_bps));
    let (ping_ms, ping_lost) = match &net.internet {
        Some(p) => (p.last_ms, p.samples > 0 && p.last_ms.is_none()),
        None => (None, false),
    };
    NetSample {
        rx_bps: rx,
        tx_bps: tx,
        ping_ms,
        ping_lost,
    }
}

pub(super) enum NetChartKind {
    Throughput,
    Latency,
}

/// Network chart paired with native GTK (Pango) header labels so Unicode arrows
/// and localized captions always benefit from font fallback.
pub(super) struct NetChart {
    pub(super) widget: gtk::Box,
    da: gtk::DrawingArea,
    max_lbl: gtk::Label,
    caption_lbl: gtk::Label,
    kind: NetChartKind,
}

impl NetChart {
    fn refresh(&self, hist: &[NetSample]) {
        let (max_text, caption_text) = match self.kind {
            NetChartKind::Throughput => throughput_labels(hist),
            NetChartKind::Latency => latency_labels(hist),
        };
        if self.max_lbl.label() != max_text {
            self.max_lbl.set_label(&max_text);
        }
        if self.caption_lbl.label() != caption_text {
            self.caption_lbl.set_label(&caption_text);
        }
        self.da.queue_draw();
    }
}

pub(super) fn push(history: &NetHistory, sample: NetSample, charts: &[&NetChart]) {
    let mut h = history.borrow_mut();
    h.remove(0);
    h.push(sample);
    for c in charts {
        c.refresh(&h);
    }
}

/// Round up to a "nice" chart ceiling: 1, 2 or 5 × 10ⁿ.
pub(super) fn nice_ceiling(v: f64) -> f64 {
    if !v.is_finite() || v <= 0.0 {
        return 1.0;
    }
    let exp = v.log10().floor();
    let base = 10f64.powf(exp);
    for m in [1.0, 2.0, 5.0, 10.0] {
        if v <= m * base + f64::EPSILON * base {
            return m * base;
        }
    }
    10.0 * base
}

fn chart_area(height: i32) -> gtk::DrawingArea {
    gtk::DrawingArea::builder()
        .content_height(height)
        .hexpand(true)
        .build()
}

fn build_chart_container(
    kind: NetChartKind,
    history: &NetHistory,
    da: gtk::DrawingArea,
) -> NetChart {
    let max_lbl = gtk::Label::builder()
        .halign(gtk::Align::Start)
        .hexpand(true)
        .css_classes(["os-net-chart-max"])
        .build();
    let caption_lbl = gtk::Label::builder()
        .halign(gtk::Align::End)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["os-net-chart-caption"])
        .build();
    let header = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .build();
    header.append(&max_lbl);
    header.append(&caption_lbl);

    let widget = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .build();
    widget.append(&header);
    widget.append(&da);

    let chart = NetChart {
        widget,
        da,
        max_lbl,
        caption_lbl,
        kind,
    };
    chart.refresh(&history.borrow());
    chart
}

fn throughput_max(hist: &[NetSample]) -> f64 {
    let peak = hist
        .iter()
        .map(|s| s.rx_bps.max(s.tx_bps))
        .fold(0.0, f64::max);
    // Floor at 64 KB/s so an idle link does not magnify noise.
    nice_ceiling(peak.max(64.0 * 1024.0))
}

fn throughput_labels(hist: &[NetSample]) -> (String, String) {
    let max = throughput_max(hist);
    let last = hist.last().copied().unwrap_or_default();
    (
        omen_types::format_rate(max),
        format!(
            "↓ {}  ↑ {}",
            omen_types::format_rate(last.rx_bps),
            omen_types::format_rate(last.tx_bps)
        ),
    )
}

fn latency_max(hist: &[NetSample]) -> f64 {
    let peak = hist.iter().filter_map(|s| s.ping_ms).fold(0.0, f64::max);
    // Floor at 20 ms: a 2 ms line should look low, not full-height.
    nice_ceiling(peak.max(20.0))
}

fn latency_labels(hist: &[NetSample]) -> (String, String) {
    let max = latency_max(hist);
    let caption = match hist.last().and_then(|s| s.ping_ms) {
        Some(ms) => format!("{} {:.1} ms", i18n::t("net_internet"), ms),
        None => i18n::t("net_internet").to_string(),
    };
    (format!("{:.0} ms", max), caption)
}

/// Throughput chart (download + upload).
pub(super) fn build_throughput_chart(history: NetHistory) -> NetChart {
    let da = chart_area(78);
    let hist_draw = history.clone();
    da.set_draw_func(move |widget, cr, w, h| {
        let hist = hist_draw.borrow();
        let max = throughput_max(&hist);
        let rx: Vec<Option<f64>> = hist.iter().map(|s| Some(s.rx_bps)).collect();
        let tx: Vec<Option<f64>> = hist.iter().map(|s| Some(s.tx_bps)).collect();
        draw_chart(
            widget,
            cr,
            w,
            h,
            max,
            &[(&rx, RX_COLOR, true), (&tx, TX_COLOR, false)],
            &[],
        );
    });
    build_chart_container(NetChartKind::Throughput, &history, da)
}

/// Latency chart (internet target), with lost pings marked.
pub(super) fn build_latency_chart(history: NetHistory) -> NetChart {
    let da = chart_area(78);
    let hist_draw = history.clone();
    da.set_draw_func(move |widget, cr, w, h| {
        let hist = hist_draw.borrow();
        let max = latency_max(&hist);
        let ping: Vec<Option<f64>> = hist.iter().map(|s| s.ping_ms).collect();
        let lost: Vec<usize> = hist
            .iter()
            .enumerate()
            .filter(|(_, s)| s.ping_lost)
            .map(|(i, _)| i)
            .collect();
        draw_chart(widget, cr, w, h, max, &[(&ping, PING_COLOR, true)], &lost);
    });
    build_chart_container(NetChartKind::Latency, &history, da)
}

/// Shared line / area chart. Series values are drawn against `max`; `None`
/// leaves a gap. `loss_marks` are sample indexes marked at the bottom edge.
fn draw_chart(
    widget: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
    w: i32,
    h: i32,
    max: f64,
    series: &[Series<'_>],
    loss_marks: &[usize],
) {
    let n = series.first().map(|s| s.0.len()).unwrap_or(0);
    if n < 2 || w <= 4 || h <= 4 {
        return;
    }
    let fg = widget.color();
    let (fr, fgc, fb) = (fg.red() as f64, fg.green() as f64, fg.blue() as f64);
    let (wf, hf) = (w as f64, h as f64);
    let (pad_t, pad_b) = (4.0, 6.0);
    let chart_h = (hf - pad_t - pad_b).max(1.0);
    let step = wf / (n - 1) as f64;
    let y_of = |v: f64| pad_t + chart_h * (1.0 - (v / max).clamp(0.0, 1.0));

    cr.set_operator(gtk::cairo::Operator::Clear);
    let _ = cr.paint();
    cr.set_operator(gtk::cairo::Operator::Over);

    cr.set_line_width(1.0);
    cr.set_source_rgba(fr, fgc, fb, 0.07);
    for p in [0.0, 0.5, 1.0] {
        let y = (pad_t + chart_h * (1.0 - p)).round() + 0.5;
        cr.move_to(0.0, y);
        cr.line_to(wf, y);
        let _ = cr.stroke();
    }

    for (values, (r, g, b), fill) in series {
        // Contiguous runs of samples, so gaps stay gaps.
        let mut runs: Vec<Vec<(f64, f64)>> = Vec::new();
        let mut cur = Vec::new();
        for (i, v) in values.iter().enumerate() {
            match v {
                Some(v) => cur.push((i as f64 * step, y_of(*v))),
                None if !cur.is_empty() => runs.push(std::mem::take(&mut cur)),
                None => {}
            }
        }
        if !cur.is_empty() {
            runs.push(cur);
        }
        for run in &runs {
            if *fill && run.len() >= 2 {
                cr.move_to(run[0].0, pad_t + chart_h);
                for &(x, y) in run {
                    cr.line_to(x, y);
                }
                cr.line_to(run[run.len() - 1].0, pad_t + chart_h);
                cr.close_path();
                let grad = gtk::cairo::LinearGradient::new(0.0, pad_t, 0.0, pad_t + chart_h);
                grad.add_color_stop_rgba(0.0, *r, *g, *b, 0.22);
                grad.add_color_stop_rgba(1.0, *r, *g, *b, 0.01);
                let _ = cr.set_source(&grad);
                let _ = cr.fill();
            }
            cr.set_line_width(2.0);
            cr.set_line_join(gtk::cairo::LineJoin::Round);
            cr.set_line_cap(gtk::cairo::LineCap::Round);
            cr.set_source_rgba(*r, *g, *b, 1.0);
            if run.len() == 1 {
                cr.arc(run[0].0, run[0].1, 1.8, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
            } else {
                cr.move_to(run[0].0, run[0].1);
                for &(x, y) in &run[1..] {
                    cr.line_to(x, y);
                }
                let _ = cr.stroke();
            }
        }
    }

    let (lr, lg, lb) = LOSS_COLOR;
    cr.set_source_rgba(lr, lg, lb, 0.95);
    for &i in loss_marks {
        cr.arc(
            i as f64 * step,
            pad_t + chart_h - 2.5,
            2.5,
            0.0,
            std::f64::consts::TAU,
        );
        let _ = cr.fill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omen_types::{NetAdapter, NetworkTelemetry, PingStats};

    #[test]
    fn nice_ceilings() {
        assert_eq!(nice_ceiling(0.0), 1.0);
        assert_eq!(nice_ceiling(3.0), 5.0);
        assert_eq!(nice_ceiling(20.0), 20.0);
        assert_eq!(nice_ceiling(21.0), 50.0);
        assert_eq!(nice_ceiling(70_000.0), 100_000.0);
        assert_eq!(nice_ceiling(f64::NAN), 1.0);
    }

    #[test]
    fn sample_sums_connected_adapters_and_marks_loss() {
        let net = NetworkTelemetry {
            adapters: vec![
                NetAdapter {
                    connected: true,
                    rx_bps: 100.0,
                    tx_bps: 10.0,
                    ..Default::default()
                },
                NetAdapter {
                    connected: true,
                    rx_bps: 50.0,
                    tx_bps: 5.0,
                    ..Default::default()
                },
                NetAdapter {
                    connected: false,
                    rx_bps: 999.0,
                    ..Default::default()
                },
            ],
            internet: Some(PingStats {
                last_ms: None,
                samples: 3,
                ..Default::default()
            }),
            gateway: None,
        };
        let s = sample_from(&net);
        assert_eq!((s.rx_bps, s.tx_bps), (150.0, 15.0));
        assert!(s.ping_lost && s.ping_ms.is_none());
        // Not measured yet (no watcher): no loss mark.
        let idle = sample_from(&NetworkTelemetry::default());
        assert!(!idle.ping_lost);
    }

    #[test]
    fn throughput_labels_include_arrows_and_idle_floor() {
        let idle = [NetSample::default()];
        let (max_lbl, caption) = throughput_labels(&idle);
        assert_eq!(max_lbl, omen_types::format_rate(100_000.0));
        assert!(caption.starts_with("↓ "));
        assert!(caption.contains("  ↑ "));
    }

    #[test]
    fn latency_labels_apply_floor_and_append_latest_ms() {
        let idle = [NetSample::default()];
        let (max_lbl, caption) = latency_labels(&idle);
        assert_eq!(max_lbl, "20 ms");
        assert_eq!(caption, i18n::t("net_internet"));

        let active = [NetSample {
            ping_ms: Some(12.34),
            ..Default::default()
        }];
        let (max_lbl, caption) = latency_labels(&active);
        assert_eq!(max_lbl, "20 ms");
        assert_eq!(caption, format!("{} 12.3 ms", i18n::t("net_internet")));
    }
}
