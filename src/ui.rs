//! Rendering of the full-screen terminal UI.

use crate::app::{APP_COMMANDS, App, ChartMode, Device, LogKind, Point};
use crate::protocol::fra1260::{self, catalog, status};
use crate::protocol::readings::fmt_si;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::symbols::Marker;
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Axis, Block, Chart, Clear, Dataset, GraphType, List, ListItem, Paragraph, Row, Table, Tabs,
    Wrap,
};
use std::time::Duration;

pub fn draw(f: &mut Frame, app: &App) {
    let [top, mid, log, hint, input] = Layout::vertical([
        Constraint::Length(5),
        Constraint::Min(10),
        Constraint::Length(12),
        Constraint::Length(1),
        Constraint::Length(3),
    ])
    .areas(f.area());

    draw_front_panel(f, app, top);
    let [left, right] =
        Layout::horizontal([Constraint::Length(46), Constraint::Min(30)]).areas(mid);
    draw_state(f, &app.dev, left);
    draw_chart(f, &app.dev, right);
    draw_log(f, app, log);
    let hint_line = match app.dev.fault {
        Some(code) => Paragraph::new(format!(
            " GENERATOR FAULT {code:02}: {}. BREAK sent; SI/RE refused. Check the cell, then :ack ",
            status::error_text(code)
        ))
        .style(Style::new().fg(Color::White).bg(Color::Red).bold()),
        None => Paragraph::new(app.hint()).style(Style::new().fg(Color::DarkGray)),
    };
    f.render_widget(hint_line, hint);
    draw_input(f, app, input);

    if app.show_help {
        draw_help(f);
    }
    if let Some(c) = &app.confirm {
        draw_confirm(
            f,
            &c.prompt,
            c.alt.as_ref().map(|(k, l, _)| format!("{k} = {l}")),
        );
    }
}

fn led(on: bool, label: &str, color: Color) -> Span<'static> {
    if on {
        Span::styled(
            format!(" {label} "),
            Style::new().fg(Color::Black).bg(color).bold(),
        )
    } else {
        Span::styled(format!(" {label} "), Style::new().fg(Color::DarkGray))
    }
}

fn draw_front_panel(f: &mut Frame, app: &App, area: Rect) {
    let d = &app.dev;
    let title = format!(
        " {}: {}{} ",
        fra1260::NAME,
        d.connection,
        d.version
            .as_deref()
            .map(|v| format!(", {v}"))
            .unwrap_or_default()
    );
    let border = if d.bus_ok && d.fault.is_none() {
        Color::Cyan
    } else {
        Color::Red
    };
    let block = Block::bordered()
        .title(title)
        .border_style(Style::new().fg(border));

    let l = d.labels();
    let stale = d
        .last_reading
        .as_ref()
        .map(|(_, t)| t.elapsed() > Duration::from_secs(5))
        .unwrap_or(true);
    let val_style = if stale {
        Style::new().fg(Color::Gray).bold()
    } else {
        Style::new().fg(Color::LightGreen).bold()
    };
    let label = |s: &str| Span::styled(format!(" [{s:<6}] "), Style::new().fg(Color::Yellow));
    let mut readings = Vec::new();
    match &d.last_reading {
        Some((r, _)) => {
            if let Some(v) = r.variable {
                readings.push(label(&l.var.0));
                readings.push(Span::styled(
                    format!("{:>15}", fmt_si(v, l.var.1)),
                    val_style,
                ));
            }
            readings.push(label(&l.p1.0));
            readings.push(Span::styled(
                format!("{:>15}", fmt_si(r.par1, l.p1.1)),
                val_style,
            ));
            readings.push(label(&l.p2.0));
            readings.push(Span::styled(
                format!("{:>15}", fmt_si(r.par2, l.p2.1)),
                val_style,
            ));
            let lim = match r.limits {
                Some(1) => "HI  ",
                Some(-1) => "LO  ",
                _ => "",
            };
            readings.push(Span::styled(
                format!("   {lim}n={}", d.reading_count),
                Style::new().fg(Color::DarkGray),
            ));
        }
        None => {
            readings.push(label(&l.p1.0));
            readings.push(Span::styled(format!("{:>15}", "-"), val_style));
            readings.push(label(&l.p2.0));
            readings.push(Span::styled(format!("{:>15}", "-"), val_style));
        }
    }

    let mut ind = vec![Span::raw(" ")];
    indicators(d, &mut ind);
    ind.push(led(d.recorder.is_some(), "● REC", Color::Red));
    if let Some(rec) = &d.recorder {
        ind.push(Span::styled(
            format!(" {}", rec.count),
            Style::new().fg(Color::Red),
        ));
    }
    if let Some(sc) = &app.script {
        ind.push(Span::styled(
            format!("  ▶ script {} ({} left)", sc.name, sc.lines.len()),
            Style::new().fg(Color::Cyan),
        ));
    }
    if !d.polling {
        ind.push(Span::styled(
            "  polling off",
            Style::new().fg(Color::Yellow),
        ));
    }

    let mut status = vec![Span::styled(" STB ", Style::new().fg(Color::DarkGray))];
    for (bit, name, is_err) in status::LEDS {
        let color = if *is_err { Color::Red } else { Color::Cyan };
        status.push(led(d.stb & bit != 0, name, color));
    }
    if let Some((code, at)) = d.last_error {
        let style = if at.elapsed() < Duration::from_secs(10) {
            Style::new().fg(Color::Red).bold()
        } else {
            Style::new().fg(Color::DarkGray)
        };
        status.push(Span::styled(
            format!("   last error {code:02}: {}", status::error_text(code)),
            style,
        ));
    }

    f.render_widget(
        Paragraph::new(vec![
            Line::from(readings),
            Line::from(ind),
            Line::from(status),
        ])
        .block(block),
        area,
    );
}

fn indicators(d: &Device, ind: &mut Vec<Span<'static>>) {
    let st = &d.state;
    let gen_type = match st.get_int("GT") {
        Some(1) => "I DRIVE",
        Some(0) => "V DRIVE",
        _ => "DRIVE ?",
    };
    // on only means "possibly on": the 1260 does not report it
    let generator = match st.get_int(fra1260::RUN) {
        Some(0) => led(false, "GEN OFF", Color::Red),
        Some(_) => led(true, "GEN ON", Color::Red),
        None => led(true, "GEN ?", Color::Yellow),
    };
    let recycling = st.get_int(fra1260::RECYCLE) == Some(1);
    let sweep = match st.get_int("SW") {
        Some(1) => "SWEEP LIN",
        Some(2) => "SWEEP LOG",
        Some(3) => "SWEEP AMPL",
        Some(4) => "SWEEP BIAS",
        _ => "SWEEP",
    };
    let source = st
        .get("SO")
        .and_then(catalog::source_name)
        .unwrap_or("source ?")
        .to_string();
    let out = match st.get_int("OP2") {
        Some(0) => "GPIB OFF",
        Some(1..=3) => "GPIB ASCII",
        Some(4) => "GPIB DUMP",
        Some(5) => "DUMP ALL",
        Some(6) => "PLOTTER",
        _ => "GPIB ?",
    };
    ind.extend([
        led(true, gen_type, Color::Blue),
        Span::raw(" "),
        generator,
        Span::raw(" "),
        led(recycling, "RECYCLE", Color::Red),
        Span::raw(" "),
        led(
            st.get_int("SW").is_some_and(|v| v != 0),
            sweep,
            Color::Magenta,
        ),
        Span::raw(" "),
        led(st.get_int(fra1260::HOLD) == Some(1), "HOLD", Color::Yellow),
        Span::raw(" "),
        led(
            st.get_int("ME").is_some_and(|v| v != 0),
            "MONITOR",
            Color::Yellow,
        ),
        Span::raw(" "),
        led(true, &source, Color::Cyan),
        Span::raw(" "),
        led(st.get_int("OP2").is_some_and(|v| v > 0), out, Color::Green),
        Span::raw(" "),
    ]);
}

fn draw_state(f: &mut Frame, d: &Device, area: Rect) {
    let groups = catalog::GROUPS;
    let group = groups[d.group_idx.min(groups.len() - 1)];
    let block = Block::bordered()
        .title(" Settings (F6/F7) ")
        .title_bottom(Line::from(" ? = not known this session ").right_aligned());
    let inner = block.inner(area);
    f.render_widget(block, area);
    let [tabs_area, table_area] =
        Layout::vertical([Constraint::Length(2), Constraint::Min(1)]).areas(inner);
    // show a window of tabs around the selection
    let start = d.group_idx.saturating_sub(1);
    let tabs = Tabs::new(groups[start..].to_vec())
        .select(d.group_idx - start)
        .highlight_style(Style::new().fg(Color::Black).bg(Color::Cyan))
        .divider("|");
    f.render_widget(tabs, tabs_area);

    let rows: Vec<Row> = catalog::CATALOG
        .iter()
        .filter(|s| s.group == group && s.setting)
        .map(|s| {
            let val = d.state.display(s);
            let style = if val == "?" {
                Style::new().fg(Color::DarkGray)
            } else {
                Style::new().fg(Color::White)
            };
            Row::new(vec![
                Span::styled(s.typed(), Style::new().fg(Color::Yellow)),
                Span::raw(s.label),
                Span::styled(val, style),
            ])
        })
        .collect();
    let table = Table::new(
        rows,
        [
            Constraint::Length(4),
            Constraint::Length(12),
            Constraint::Min(10),
        ],
    )
    .header(
        Row::new(vec!["Cmd", "Setting", "Value"])
            .style(Style::new().add_modifier(Modifier::UNDERLINED)),
    );
    f.render_widget(table, table_area);
}

fn bounds(vals: impl Iterator<Item = f64>) -> [f64; 2] {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in vals.filter(|v| v.is_finite()) {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    if !lo.is_finite() {
        return [0.0, 1.0];
    }
    let span = hi - lo;
    let pad = if span > 0.0 {
        span * 0.05
    } else {
        lo.abs().max(1e-12) * 0.1
    };
    [lo - pad, hi + pad]
}

/// Axis labels; `log` means the axis values are log10 of the quantity.
fn axis_labels(b: [f64; 2], unit: &str, log: bool) -> Vec<Line<'static>> {
    let mid = (b[0] + b[1]) / 2.0;
    [b[0], mid, b[1]]
        .iter()
        .map(|v| {
            let x = if log { 10f64.powf(*v) } else { *v };
            Line::from(fmt_si(x, unit))
        })
        .collect()
}

/// Plot positive data spanning more than ~2 decades on a log axis.
fn wants_log(vals: &[f64]) -> bool {
    let (mut lo, mut hi) = (f64::INFINITY, 0f64);
    for v in vals {
        if *v <= 0.0 || !v.is_finite() {
            return false;
        }
        lo = lo.min(*v);
        hi = hi.max(*v);
    }
    !vals.is_empty() && hi / lo > 50.0
}

fn draw_chart(f: &mut Frame, d: &Device, area: Rect) {
    let l = d.labels();
    let (n1, u1) = (l.p1.0.clone(), l.p1.1);
    let (n2, u2) = (l.p2.0.clone(), l.p2.1);
    let next = match d.chart_mode {
        ChartMode::Bode => "Nyquist",
        ChartMode::Xy => "time",
        ChartMode::Time => "Bode",
    };
    match d.chart_mode {
        ChartMode::Time => {
            let [a, b] =
                Layout::vertical([Constraint::Ratio(1, 2), Constraint::Ratio(1, 2)]).areas(area);
            let d1: Vec<(f64, f64)> = d.points.iter().map(|p| (p.t, p.p1)).collect();
            let d2: Vec<(f64, f64)> = d.points.iter().map(|p| (p.t, p.p2)).collect();
            time_chart(
                f,
                a,
                &format!(" {n1} vs time (F5: {next}) "),
                &d1,
                u1,
                Color::LightGreen,
            );
            time_chart(
                f,
                b,
                &format!(" {n2} vs time "),
                &d2,
                u2,
                Color::LightMagenta,
            );
        }
        ChartMode::Bode => {
            // join the points in frequency order, not in the order they arrived
            let pts = by_variable(d);
            let xs: Vec<f64> = pts.iter().filter_map(|p| p.var).collect();
            let xlog = l.var.1 == "Hz" && xs.iter().all(|x| *x > 0.0);
            let [a, b] =
                Layout::vertical([Constraint::Ratio(1, 2), Constraint::Ratio(1, 2)]).areas(area);
            let x = |v: f64| if xlog { v.log10() } else { v };
            let p1: Vec<f64> = pts.iter().map(|p| p.p1).collect();
            let p2: Vec<f64> = pts.iter().map(|p| p.p2).collect();
            for (area, vals, name, unit, color, title) in [
                (
                    a,
                    &p1,
                    &n1,
                    u1,
                    Color::LightGreen,
                    format!(" Bode: {n1} vs {} (F5: {next}) ", l.var.0),
                ),
                (
                    b,
                    &p2,
                    &n2,
                    u2,
                    Color::LightMagenta,
                    format!(" Bode: {n2} vs {} ", l.var.0),
                ),
            ] {
                // log scale only for magnitudes: never for angles, dB or times
                let ylog = !matches!(unit, "°" | "dB" | "s") && wants_log(vals);
                let data: Vec<(f64, f64)> = pts
                    .iter()
                    .zip(vals.iter())
                    .map(|(p, v)| (x(p.var.unwrap_or(0.0)), if ylog { v.log10() } else { *v }))
                    .collect();
                xy_chart(
                    f,
                    area,
                    &title,
                    &data,
                    (&l.var.0, l.var.1, xlog),
                    (name, unit, ylog),
                    color,
                );
            }
        }
        ChartMode::Xy => {
            let sign = if l.negate_y { -1.0 } else { 1.0 };
            // a polar result (r, θ in degrees) is drawn as a complex-plane plot
            let polar = u2 == "°" && u1 != "dB";
            let (xname, yname, yunit) = if polar {
                let base = l.p1.0.trim_matches('|').to_string();
                let y = format!("{}{base}\"", if l.negate_y { "−" } else { "" });
                (format!("{base}'"), y, u1)
            } else if l.negate_y {
                (n1.clone(), format!("−{n2}"), u2)
            } else {
                (n1.clone(), n2.clone(), u2)
            };
            let data: Vec<(f64, f64)> = by_variable(d)
                .iter()
                .map(|p| {
                    if polar {
                        let th = p.p2.to_radians();
                        (p.p1 * th.cos(), sign * p.p1 * th.sin())
                    } else {
                        (p.p1, sign * p.p2)
                    }
                })
                .collect();
            xy_chart(
                f,
                area,
                &format!(" Nyquist: {yname} vs {xname} (F5: {next}) "),
                &data,
                (&xname, u1, false),
                (&yname, yunit, false),
                Color::LightCyan,
            );
        }
    }
}

/// The device's points that have a sweep variable, sorted by it.
fn by_variable(d: &Device) -> Vec<&Point> {
    let mut pts: Vec<&Point> = d.points.iter().filter(|p| p.var.is_some()).collect();
    pts.sort_by(|a, b| {
        a.var
            .partial_cmp(&b.var)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    pts
}

/// A line through the points plus a dot on each one, so that a single
/// measurement (which draws no line) is still visible.
fn line_and_dots(data: &[(f64, f64)], color: Color) -> Vec<Dataset<'_>> {
    vec![
        Dataset::default()
            .marker(Marker::Braille)
            .graph_type(GraphType::Line)
            .style(Style::new().fg(color))
            .data(data),
        Dataset::default()
            .marker(Marker::Dot)
            .graph_type(GraphType::Scatter)
            .style(Style::new().fg(color).bold())
            .data(data),
    ]
}

fn xy_chart(
    f: &mut Frame,
    area: Rect,
    title: &str,
    data: &[(f64, f64)],
    (xname, xunit, xlog): (&str, &str, bool),
    (yname, yunit, ylog): (&str, &str, bool),
    color: Color,
) {
    let xb = bounds(data.iter().map(|p| p.0));
    let yb = bounds(data.iter().map(|p| p.1));
    let ds = line_and_dots(data, color);
    let log_tag = |log: bool| if log { " (log)" } else { "" };
    let chart = Chart::new(ds)
        .block(Block::bordered().title(title.to_string()))
        .x_axis(
            Axis::default()
                .title(format!("{xname}{}", log_tag(xlog)))
                .bounds(xb)
                .labels(axis_labels(xb, xunit, xlog)),
        )
        .y_axis(
            Axis::default()
                .title(format!("{yname}{}", log_tag(ylog)))
                .bounds(yb)
                .labels(axis_labels(yb, yunit, ylog)),
        );
    f.render_widget(chart, area);
}

fn time_chart(
    f: &mut Frame,
    area: Rect,
    title: &str,
    data: &[(f64, f64)],
    unit: &str,
    color: Color,
) {
    let xb = match (data.first(), data.last()) {
        (Some(a), Some(b)) if b.0 > a.0 => [a.0, b.0],
        (Some(a), _) => [a.0, a.0 + 1.0],
        _ => [0.0, 1.0],
    };
    let yb = bounds(data.iter().map(|p| p.1));
    let ds = line_and_dots(data, color);
    let chart = Chart::new(ds)
        .block(Block::bordered().title(title.to_string()))
        .x_axis(Axis::default().bounds(xb).labels(vec![
            Line::from(format!("{:.1}s", xb[0])),
            Line::from(format!("{:.1}s", xb[1])),
        ]))
        .y_axis(
            Axis::default()
                .bounds(yb)
                .labels(axis_labels(yb, unit, false)),
        );
    f.render_widget(chart, area);
}

fn draw_log(f: &mut Frame, app: &App, area: Rect) {
    let h = area.height.saturating_sub(2) as usize;
    let end = app.log.len().saturating_sub(app.log_scroll);
    let start = end.saturating_sub(h);
    let items: Vec<ListItem> = app
        .log
        .range(start..end)
        .map(|l| {
            let (tag, color) = match l.kind {
                LogKind::Sent => (">>", Color::Cyan),
                LogKind::Reply => ("<<", Color::White),
                LogKind::Info => ("  ", Color::Gray),
                LogKind::Ok => ("✓ ", Color::Green),
                LogKind::Warn => ("! ", Color::Yellow),
                LogKind::Error => ("✗ ", Color::Red),
                LogKind::Data => ("  ", Color::LightGreen),
            };
            ListItem::new(Line::from(vec![
                Span::styled(format!("{} ", l.time), Style::new().fg(Color::DarkGray)),
                Span::styled(format!("{tag} {}", l.text), Style::new().fg(color)),
            ]))
        })
        .collect();
    let title = if app.log_scroll > 0 {
        format!(" Log (scrolled {}, PgDn) ", app.log_scroll)
    } else {
        " Log (PgUp/PgDn) ".to_string()
    };
    f.render_widget(List::new(items).block(Block::bordered().title(title)), area);
}

fn draw_input(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::bordered()
        .title(" Command ")
        .border_style(Style::new().fg(Color::Yellow));
    let inner = block.inner(area);
    let width = inner.width.saturating_sub(3) as usize;
    let chars: Vec<char> = app.input.text.chars().collect();
    let offset = app.input.cursor.saturating_sub(width);
    let visible: String = chars.iter().skip(offset).take(width).collect();
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("> ", Style::new().fg(Color::Yellow)),
            Span::raw(visible),
        ]))
        .block(block),
        area,
    );
    if app.confirm.is_none() && !app.show_help {
        f.set_cursor_position(Position::new(
            inner.x + 2 + (app.input.cursor - offset) as u16,
            inner.y,
        ));
    }
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

fn draw_confirm(f: &mut Frame, prompt: &str, alt: Option<String>) {
    let area = centered(f.area(), 70, 7);
    f.render_widget(Clear, area);
    let mut keys = String::from("y = yes   n / Esc = no");
    if let Some(a) = alt {
        keys.push_str(&format!("   {a}"));
    }
    f.render_widget(
        Paragraph::new(vec![
            Line::from(prompt.to_string()).bold(),
            Line::from(""),
            Line::from(keys).fg(Color::Yellow),
        ])
        .wrap(Wrap { trim: true })
        .block(
            Block::bordered()
                .title(" Confirm ")
                .border_style(Style::new().fg(Color::Red)),
        ),
        area,
    );
}

fn draw_help(f: &mut Frame) {
    let area = centered(f.area(), 104, 48);
    f.render_widget(Clear, area);
    let mut lines = vec![Line::from("Keys").bold().fg(Color::Cyan)];
    lines.push(Line::from(
        "  Esc Esc / Ctrl-B  BREAK (BK)    Esc  abort script (runs its cleanup)",
    ));
    lines.push(Line::from(
        "  F2 single (SI)   F3 recycle (RE) when the generator is off, else stop (BK)   F4 hold (HS)   F5 chart",
    ));
    lines.push(Line::from(
        "  F6/F7 settings group   PgUp/PgDn log   Tab complete   ↑/↓ history",
    ));
    lines.push(Line::from("  Ctrl-L clear log   Ctrl-C / :quit  exit"));
    lines.push(Line::from(""));
    lines.push(
        Line::from(format!("{} commands", fra1260::NAME))
            .bold()
            .fg(Color::Cyan),
    );
    lines.push(Line::from(
        "  Native commands, several separated by ';'   e.g.  FR1000; VA0.01; SO1,3; CZ1; SI",
    ));
    lines.push(Line::from(
        "  Append ? to read any setting back (FR? RA1? SO?); ER? VN? FP0? *IDN? *STB?",
    ));
    lines.push(Line::from(format!(
        "  Groups: {}",
        catalog::GROUPS.join(", ")
    )));
    lines.push(Line::from(""));
    lines.push(Line::from("Application commands").bold().fg(Color::Cyan));
    for (n, desc) in APP_COMMANDS {
        lines.push(Line::from(vec![
            Span::styled(format!("  {n:<10}"), Style::new().fg(Color::Yellow)),
            Span::raw(desc.to_string()),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from("Esc / F1 / q to close").fg(Color::DarkGray));
    f.render_widget(
        Paragraph::new(lines).block(Block::bordered().title(" Help ")),
        area,
    );
}
