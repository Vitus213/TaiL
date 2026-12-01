use std::{
    io::{self, IsTerminal, Stdout},
    panic::{self, PanicHookInfo},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use chrono::{Local, NaiveDate, Timelike};
use crossterm::{
    cursor::{Hide, Show},
    event::{
        self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Frame, Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Gauge, Paragraph, Wrap},
};

use crate::{
    api::Client,
    model::{DayUsage, Snapshot, TitleUsage, format_duration as duration},
};

type PanicHook = Arc<dyn Fn(&PanicHookInfo<'_>) + Send + Sync + 'static>;

const TITLES_EVERY: Duration = Duration::from_secs(10);
const WEEK_EVERY: Duration = Duration::from_secs(30);
/// Two-row bar glyphs from empty to full.
const BLOCKS: [&str; 5] = [" ", "▂", "▄", "▆", "█"];

struct TerminalGuard {
    previous_hook: Option<PanicHook>,
}

impl TerminalGuard {
    fn enter() -> Result<Self> {
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            bail!("the interactive view requires a terminal on stdin and stdout");
        }
        let previous_hook: PanicHook = Arc::from(panic::take_hook());
        let hook = Arc::clone(&previous_hook);
        panic::set_hook(Box::new(move |info| {
            restore_terminal();
            hook(info);
        }));
        let guard = Self {
            previous_hook: Some(previous_hook),
        };
        enable_raw_mode().context("enabling terminal raw mode")?;
        execute!(
            io::stdout(),
            EnterAlternateScreen,
            EnableBracketedPaste,
            Hide
        )
        .context("entering terminal screen")?;
        Ok(guard)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
        // Setting a panic hook while unwinding itself panics. The installed hook
        // has already restored the screen before printing the panic diagnostic.
        if !std::thread::panicking()
            && let Some(previous) = self.previous_hook.take()
        {
            panic::set_hook(Box::new(move |info| previous(info)));
        }
    }
}

fn restore_terminal() {
    let _ = disable_raw_mode();
    let _ = execute!(
        io::stdout(),
        DisableBracketedPaste,
        LeaveAlternateScreen,
        Show
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Duration,
    Name,
}

struct View {
    date: NaiveDate,
    snapshot: Option<Snapshot>,
    error: Option<String>,
    last_success: Option<Instant>,
    sort: Sort,
    query: String,
    searching: bool,
    help: bool,
    indices: Vec<usize>,
    selected: usize,
    offset: usize,
    body: Rect,
    details_date: Option<NaiveDate>,
    titles: Option<(String, Instant, Vec<TitleUsage>)>,
    titles_error: Option<String>,
    week: Option<(Instant, Vec<DayUsage>)>,
    week_error: Option<String>,
}

impl View {
    fn new(date: NaiveDate) -> Self {
        Self {
            date,
            snapshot: None,
            error: None,
            last_success: None,
            sort: Sort::Duration,
            query: String::new(),
            searching: false,
            help: false,
            indices: Vec::new(),
            selected: 0,
            offset: 0,
            body: Rect::new(0, 0, 0, 0),
            details_date: None,
            titles: None,
            titles_error: None,
            week: None,
            week_error: None,
        }
    }

    fn refresh(&mut self, client: &Client) {
        match client.snapshot(self.date) {
            Ok(snapshot) => {
                let apps_changed = self.snapshot.as_ref().is_none_or(|previous| {
                    previous.apps.len() != snapshot.apps.len()
                        || previous.apps.iter().zip(&snapshot.apps).any(|(old, new)| {
                            old.app != new.app || old.seconds.to_bits() != new.seconds.to_bits()
                        })
                });
                self.snapshot = Some(snapshot);
                self.error = None;
                self.last_success = Some(Instant::now());
                if apps_changed {
                    self.reindex();
                }
            }
            Err(error) => {
                // Retain both data and its original date. A failed date change
                // must never relabel yesterday's cached data as today's data.
                self.error = Some(format!("{error:#}"));
            }
        }
        self.refresh_details(client);
    }

    fn reindex(&mut self) {
        self.indices.clear();
        if let Some(snapshot) = &self.snapshot {
            let query = self.query.to_lowercase();
            self.indices
                .extend(snapshot.apps.iter().enumerate().filter_map(|(index, app)| {
                    (query.is_empty() || app.app.to_lowercase().contains(&query)).then_some(index)
                }));
            self.indices.sort_unstable_by(|&left, &right| {
                let left = &snapshot.apps[left];
                let right = &snapshot.apps[right];
                match self.sort {
                    Sort::Duration => seconds(right.seconds)
                        .total_cmp(&seconds(left.seconds))
                        .then_with(|| left.app.cmp(&right.app)),
                    Sort::Name => left
                        .app
                        .cmp(&right.app)
                        .then_with(|| seconds(right.seconds).total_cmp(&seconds(left.seconds))),
                }
            });
        }
        self.selected = self.selected.min(self.indices.len().saturating_sub(1));
        self.offset = self.offset.min(self.selected);
    }

    /// Secondary queries for the full dashboard run at a slower cadence than
    /// the per-second snapshot; failures keep the panel and retry later.
    fn refresh_details(&mut self, client: &Client) {
        if self.details_date != Some(self.date) {
            self.details_date = Some(self.date);
            self.titles = None;
            self.week = None;
        }
        if !wide(self.body) {
            return;
        }
        let selected = self.indices.get(self.selected).and_then(|&index| {
            self.snapshot
                .as_ref()
                .map(|snapshot| snapshot.apps[index].app.clone())
        });
        if let Some(app) = selected {
            let stale = self
                .titles
                .as_ref()
                .is_none_or(|(cached, at, _)| cached != &app || at.elapsed() >= TITLES_EVERY);
            if stale {
                let fetched = Instant::now();
                match client.titles(self.date, &app, 8) {
                    Ok(titles) => {
                        self.titles = Some((app, fetched, titles));
                        self.titles_error = None;
                    }
                    Err(error) => {
                        self.titles_error = Some(format!("{error:#}"));
                        self.titles = Some((app, fetched, Vec::new()));
                    }
                }
            }
        } else {
            self.titles = None;
        }
        if self
            .week
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() >= WEEK_EVERY)
        {
            let fetched = Instant::now();
            match client.week(self.date) {
                Ok(days) => {
                    self.week = Some((fetched, days));
                    self.week_error = None;
                }
                Err(error) => {
                    self.week_error = Some(format!("{error:#}"));
                    self.week = Some((fetched, Vec::new()));
                }
            }
        }
    }

    fn change_query(&mut self) {
        self.selected = 0;
        self.offset = 0;
        self.reindex();
    }

    fn append_query(&mut self, text: &str) {
        let remaining = 256usize.saturating_sub(self.query.chars().count());
        self.query
            .extend(text.chars().filter(|ch| !ch.is_control()).take(remaining));
        self.change_query();
    }

    fn key(&mut self, key: KeyEvent) -> Action {
        if key.kind == KeyEventKind::Release {
            return Action::None;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Action::Quit;
        }
        if self.searching {
            match key.code {
                KeyCode::Esc => {
                    self.searching = false;
                    self.query.clear();
                    self.change_query();
                }
                KeyCode::Enter => self.searching = false,
                KeyCode::Backspace => {
                    self.query.pop();
                    self.change_query();
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.query.clear();
                    self.change_query();
                }
                KeyCode::Char(ch)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    let mut utf8 = [0; 4];
                    self.append_query(ch.encode_utf8(&mut utf8));
                }
                _ => {}
            }
            return Action::None;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return Action::Quit,
            KeyCode::Char('?') => self.help = !self.help,
            KeyCode::Char('/') => {
                self.help = false;
                self.searching = true;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.selected = self
                    .selected
                    .saturating_add(1)
                    .min(self.indices.len().saturating_sub(1));
            }
            KeyCode::Char('k') | KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Left => {
                if let Some(date) = self.date.pred_opt() {
                    self.date = date;
                    return Action::Refresh;
                }
            }
            KeyCode::Right => {
                if let Some(date) = self.date.succ_opt() {
                    self.date = date;
                    return Action::Refresh;
                }
            }
            KeyCode::Char('t') => {
                self.date = Local::now().date_naive();
                return Action::Refresh;
            }
            KeyCode::Char('r') => return Action::Refresh,
            KeyCode::Char('s') => {
                self.sort = if self.sort == Sort::Duration {
                    Sort::Name
                } else {
                    Sort::Duration
                };
                self.reindex();
            }
            _ => {}
        }
        Action::None
    }

    fn draw(&mut self, frame: &mut Frame<'_>) {
        let area = frame.area();
        if area.is_empty() {
            return;
        }
        // At very small heights, prioritize freshness/error information over
        // decoration. Paragraphs and widgets clip by terminal cell width.
        if area.height <= 3 {
            self.draw_status(frame, area);
            return;
        }
        let status_height = if self.error.is_some() {
            if area.height >= 7 { 3 } else { 2 }
        } else {
            1
        };
        let header_height = if area.height >= 9 { 3 } else { 1 };
        let footer_height = if area.height >= 6 { 1 } else { 0 };
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(header_height),
                Constraint::Length(status_height),
                Constraint::Min(0),
                Constraint::Length(footer_height),
            ])
            .split(area);
        self.draw_header(frame, chunks[0]);
        self.draw_status(frame, chunks[1]);
        self.body = chunks[2];
        if chunks[2].height > 0 && wide(chunks[2]) {
            // Full dashboard: hourly timeline, three columns, weekly strip.
            let rows = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(4),
                    Constraint::Min(0),
                    Constraint::Length(3),
                ])
                .split(chunks[2]);
            self.draw_timeline(frame, rows[0]);
            let columns = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([
                    Constraint::Percentage(52),
                    Constraint::Percentage(24),
                    Constraint::Percentage(24),
                ])
                .split(rows[1]);
            self.draw_apps(frame, columns[0]);
            self.draw_titles(frame, columns[1]);
            self.draw_focus(frame, columns[2]);
            self.draw_week(frame, rows[2]);
        } else if chunks[2].height > 0 && chunks[2].width >= 90 && chunks[2].height >= 6 {
            let body = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(64), Constraint::Percentage(36)])
                .split(chunks[2]);
            self.draw_apps(frame, body[0]);
            self.draw_focus(frame, body[1]);
        } else if chunks[2].height >= 9 {
            let body = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Min(4), Constraint::Length(4)])
                .split(chunks[2]);
            self.draw_apps(frame, body[0]);
            self.draw_focus(frame, body[1]);
        } else if chunks[2].height > 0 {
            self.draw_apps(frame, chunks[2]);
        }
        if footer_height > 0 {
            self.draw_footer(frame, chunks[3]);
        }
        if self.help {
            draw_help(frame, area);
        }
    }

    fn draw_header(&self, frame: &mut Frame<'_>, area: Rect) {
        let host = self
            .snapshot
            .as_ref()
            .map_or("awaiting host", |snapshot| snapshot.host.as_str());
        let header = Line::from(vec![
            Span::styled(" TaiL ", accent().add_modifier(Modifier::BOLD)),
            Span::raw(format!("{}  ", self.date)),
            Span::styled(host, dim()),
        ]);
        frame.render_widget(
            Paragraph::new(header),
            Rect {
                height: area.height.min(1),
                ..area
            },
        );
        if area.height < 3 {
            return;
        }
        let active = self
            .snapshot
            .as_ref()
            .map_or(0.0, |s| seconds(s.active_seconds));
        let idle = self
            .snapshot
            .as_ref()
            .map_or(0.0, |s| seconds(s.idle_seconds));
        let label = if self.snapshot.is_some() {
            format!("active {}  |  idle {}", duration(active), duration(idle))
        } else {
            "active —  |  idle —".to_owned()
        };
        let bar_area = Rect {
            x: area.x,
            y: area.y.saturating_add(1),
            width: area.width,
            height: 1,
        };
        frame.render_widget(
            Gauge::default()
                .ratio(ratio(active, active + idle))
                .gauge_style(Style::default().fg(Color::Green).bg(Color::Yellow))
                .label(label),
            bar_area,
        );
    }

    fn draw_status(&self, frame: &mut Frame<'_>, area: Rect) {
        let mut lines = Vec::new();
        if let Some(error) = &self.error {
            let age = self.last_success.map_or_else(
                || "no successful response".to_owned(),
                |last| {
                    format!(
                        "last response {} ago",
                        duration(last.elapsed().as_secs_f64())
                    )
                },
            );
            lines.push(Line::styled(
                format!(" STALE  {age}"),
                warning().add_modifier(Modifier::BOLD),
            ));
            lines.push(Line::styled(format!(" {error}"), warning()));
            if let Some(snapshot) = &self.snapshot {
                lines.push(Line::styled(
                    format!(" Cached data: {} · {}", snapshot.date, snapshot.status),
                    warning(),
                ));
            }
        } else if let Some(snapshot) = &self.snapshot {
            let current_date = self.date == Local::now().date_naive();
            let matches_date = snapshot.date == self.date.to_string();
            let healthy =
                snapshot.status.starts_with("recording") || snapshot.status.starts_with("idle");
            let (label, style) = if !matches_date {
                ("STALE", warning())
            } else if current_date && healthy {
                ("LIVE", Style::default().fg(Color::Green))
            } else if current_date {
                ("ATTENTION", warning())
            } else {
                ("HISTORY", accent())
            };
            let cached = if matches_date {
                String::new()
            } else {
                format!(" · cached {}", snapshot.date)
            };
            lines.push(Line::styled(
                format!(" {label}  {}{cached}", snapshot.status),
                style,
            ));
        } else {
            lines.push(Line::styled(
                " CONNECTING  awaiting ActivityWatch",
                warning(),
            ));
        }
        frame.render_widget(Paragraph::new(lines), area);
    }

    fn draw_apps(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let order = if self.sort == Sort::Duration {
            "time ↓"
        } else {
            "name ↑"
        };
        let title = format!(" Applications · {} · {order} ", self.indices.len());
        let block = Block::default()
            .borders(Borders::TOP)
            .title(title)
            .border_style(dim());
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if inner.height == 0 || inner.width == 0 {
            return;
        }
        let Some(snapshot) = &self.snapshot else {
            frame.render_widget(Paragraph::new(" Waiting for data…").style(dim()), inner);
            return;
        };
        if self.indices.is_empty() {
            let message = if self.query.is_empty() {
                " No application activity recorded."
            } else {
                " No matching applications."
            };
            frame.render_widget(Paragraph::new(message).style(dim()), inner);
            return;
        }
        let available = usize::from(inner.height);
        if self.selected < self.offset {
            self.offset = self.selected;
        } else if self.selected >= self.offset.saturating_add(available) {
            self.offset = self.selected.saturating_add(1).saturating_sub(available);
        }
        let total = seconds(snapshot.active_seconds);
        for (row_number, &index) in self
            .indices
            .iter()
            .skip(self.offset)
            .take(available)
            .enumerate()
        {
            let app = &snapshot.apps[index];
            let selected = self.offset + row_number == self.selected;
            let row = Rect {
                x: inner.x,
                y: inner.y.saturating_add(row_number as u16),
                width: inner.width,
                height: 1,
            };
            let base = if selected {
                Style::default().add_modifier(Modifier::REVERSED)
            } else {
                Style::default()
            };
            let marker = if selected { "> " } else { "  " };
            if row.width < 28 {
                let columns = Layout::default()
                    .direction(Direction::Horizontal)
                    .constraints([Constraint::Min(0), Constraint::Length(9)])
                    .split(row);
                frame.render_widget(
                    Paragraph::new(format!("{marker}{}", app.app)).style(base),
                    columns[0],
                );
                frame.render_widget(
                    Paragraph::new(duration(app.seconds))
                        .style(base)
                        .right_aligned(),
                    columns[1],
                );
            } else {
                let columns = Layout::default()
                    .direction(Direction::Horizontal)
                    .constraints([
                        Constraint::Min(8),
                        Constraint::Length(10),
                        Constraint::Percentage(27),
                    ])
                    .split(row);
                frame.render_widget(
                    Paragraph::new(format!("{marker}{}", app.app)).style(base),
                    columns[0],
                );
                frame.render_widget(
                    Paragraph::new(duration(app.seconds))
                        .style(base)
                        .right_aligned(),
                    columns[1],
                );
                let share = ratio(seconds(app.seconds), total);
                frame.render_widget(
                    Gauge::default()
                        .ratio(share)
                        .label(format!("{:.1}%", share * 100.0))
                        .gauge_style(accent())
                        .style(base),
                    columns[2],
                );
            }
        }
    }

    fn draw_focus(&self, frame: &mut Frame<'_>, area: Rect) {
        let block = Block::default()
            .borders(Borders::TOP)
            .title(" Current focus ")
            .border_style(dim());
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let Some(snapshot) = &self.snapshot else {
            frame.render_widget(
                Paragraph::new(" Awaiting collector data").style(dim()),
                inner,
            );
            return;
        };
        let mut lines = Vec::new();
        if self.error.is_some() {
            lines.push(Line::styled("STALE · last reported focus", warning()));
        } else if self.date != Local::now().date_naive() {
            lines.push(Line::styled("Focus reported with this snapshot", dim()));
        }
        lines.push(Line::styled(
            snapshot
                .current_app
                .as_deref()
                .unwrap_or("No focused application reported"),
            accent(),
        ));
        lines.push(Line::from(
            snapshot
                .current_title
                .as_deref()
                .unwrap_or("No window title reported"),
        ));
        if let Some(&index) = self.indices.get(self.selected) {
            let app = &snapshot.apps[index];
            lines.push(Line::default());
            lines.push(Line::styled("Selected application", dim()));
            lines.push(Line::from(app.app.as_str()));
            lines.push(Line::from(format!(
                "{} · {:.1}% of active time",
                duration(app.seconds),
                ratio(seconds(app.seconds), seconds(snapshot.active_seconds)) * 100.0
            )));
        }
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
    }

    fn draw_timeline(&self, frame: &mut Frame<'_>, area: Rect) {
        let timeline = self.snapshot.as_ref().map(|snapshot| snapshot.timeline);
        let peak = timeline
            .map(|hours| hours.iter().copied().fold(0.0, f64::max))
            .unwrap_or(0.0);
        let title = if peak > 0.0 {
            let hour = timeline
                .unwrap_or_default()
                .iter()
                .enumerate()
                .max_by(|(_, left), (_, right)| left.total_cmp(right))
                .map_or(0, |(hour, _)| hour);
            format!(
                " Timeline · active per hour · peak {hour:02}:00 {} ",
                duration(peak)
            )
        } else {
            " Timeline · active per hour ".to_owned()
        };
        let block = Block::default()
            .borders(Borders::TOP)
            .title(title)
            .border_style(dim());
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if inner.height < 3 || inner.width < 48 {
            return;
        }
        let now = Local::now();
        let current = (self.date == now.date_naive()).then_some(now.hour() as usize);
        let columns = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Ratio(1, 24); 24])
            .split(inner);
        for (hour, column) in columns.iter().enumerate() {
            let rows = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Min(0),
                ])
                .split(*column);
            let value = timeline.map_or(0.0, |hours| seconds(hours[hour]));
            let levels = (ratio(value, peak) * 8.0).round() as usize;
            let fill = |level: usize| {
                BLOCKS[level.min(4)].repeat(usize::from(column.width.saturating_sub(1)))
            };
            let bar_style = if current == Some(hour) {
                Style::default().fg(Color::Green)
            } else {
                accent()
            };
            frame.render_widget(
                Paragraph::new(fill(levels.saturating_sub(4))).style(bar_style),
                rows[0],
            );
            frame.render_widget(
                Paragraph::new(fill(levels.min(4))).style(bar_style),
                rows[1],
            );
            frame.render_widget(
                Paragraph::new(format!("{hour:02}")).style(if current == Some(hour) {
                    Style::default()
                        .fg(Color::Green)
                        .add_modifier(Modifier::BOLD)
                } else {
                    dim()
                }),
                rows[2],
            );
        }
    }

    fn draw_titles(&self, frame: &mut Frame<'_>, area: Rect) {
        let app = self
            .indices
            .get(self.selected)
            .and_then(|&index| self.snapshot.as_ref().map(|s| s.apps[index].app.as_str()));
        let title = match app {
            Some(app) => format!(" Titles · {app} "),
            None => " Titles ".to_owned(),
        };
        let block = Block::default()
            .borders(Borders::TOP)
            .title(title)
            .border_style(dim());
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if inner.height == 0 || inner.width == 0 {
            return;
        }
        let lines: Vec<Line> = match app {
            None => vec![Line::styled(" No application selected", dim())],
            Some(app) => match &self.titles {
                Some((cached, _, titles)) if cached == app => {
                    if titles.is_empty() {
                        vec![Line::styled(
                            format!(
                                " {}",
                                self.titles_error
                                    .as_deref()
                                    .unwrap_or("No window titles recorded")
                            ),
                            if self.titles_error.is_some() {
                                warning()
                            } else {
                                dim()
                            },
                        )]
                    } else {
                        let name_width = usize::from(inner.width.saturating_sub(7)).max(1);
                        titles
                            .iter()
                            .take(usize::from(inner.height))
                            .map(|title| {
                                Line::from(vec![
                                    Span::raw(format!(
                                        "{:<width$}",
                                        clip(&title.title, name_width),
                                        width = name_width
                                    )),
                                    Span::styled(duration(title.seconds), dim()),
                                ])
                            })
                            .collect()
                    }
                }
                _ => vec![Line::styled(" Loading…", dim())],
            },
        };
        frame.render_widget(Paragraph::new(lines), inner);
    }

    fn draw_week(&self, frame: &mut Frame<'_>, area: Rect) {
        let block = Block::default()
            .borders(Borders::TOP)
            .title(" Last 7 days ")
            .border_style(dim());
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if inner.height < 2 || inner.width < 28 {
            return;
        }
        let Some((_, days)) = &self.week else {
            frame.render_widget(Paragraph::new(" Loading…").style(dim()), inner);
            return;
        };
        if days.is_empty() {
            frame.render_widget(
                Paragraph::new(format!(
                    " {}",
                    self.week_error.as_deref().unwrap_or("No daily totals")
                ))
                .style(warning()),
                inner,
            );
            return;
        }
        let peak = days
            .iter()
            .map(|day| seconds(day.seconds))
            .fold(0.0, f64::max);
        let columns = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Ratio(1, 7); 7])
            .split(inner);
        for (day, column) in days.iter().zip(columns.iter()) {
            let rows = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(1), Constraint::Min(0)])
                .split(*column);
            frame.render_widget(
                Paragraph::new(format!("{}", day.date.format("%a %d"))).style(
                    if day.date == self.date {
                        accent()
                    } else {
                        dim()
                    },
                ),
                rows[0],
            );
            frame.render_widget(
                Gauge::default()
                    .ratio(ratio(seconds(day.seconds), peak))
                    .label(duration(day.seconds))
                    .gauge_style(accent()),
                rows[1],
            );
        }
    }

    fn draw_footer(&self, frame: &mut Frame<'_>, area: Rect) {
        let text = if self.searching {
            format!("/{}▏  Enter apply · Esc clear", self.query)
        } else if !self.query.is_empty() {
            format!(
                "/{}  · / edit · j/k move · ←/→ day · t today · r refresh · s sort · ? help · q quit",
                self.query
            )
        } else if area.width < 65 {
            "j/k move  ←/→ day  / search  ? help  q quit".to_owned()
        } else {
            "j/k move  ←/→ day  t today  r refresh  / search  s sort  ? help  q/Esc quit".to_owned()
        };
        frame.render_widget(
            Paragraph::new(text).style(if self.searching { accent() } else { dim() }),
            area,
        );
    }
}

enum Action {
    None,
    Quit,
    Refresh,
}

/// Runs the view only for the lifetime of this call; no UI worker remains resident.
pub fn run(client: Client, date: NaiveDate, refresh_seconds: u64) -> Result<()> {
    let interval = Duration::from_secs(refresh_seconds.max(1));
    Instant::now()
        .checked_add(interval)
        .context("refresh interval is too large")?;
    let _guard = TerminalGuard::enter()?;
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal: Terminal<CrosstermBackend<Stdout>> = Terminal::new(backend)?;
    let mut view = View::new(date);
    let mut refresh_due = true;
    let mut deadline = Instant::now();
    loop {
        if refresh_due || Instant::now() >= deadline {
            // A blocking request must never leave LIVE on screen indefinitely:
            // show STALE after an error and REFRESHING until the first response
            // or when the last good response is older than two intervals.
            let pending = if view.error.is_some() {
                Some(" STALE  retrying ActivityWatch…")
            } else if view
                .last_success
                .is_none_or(|at| at.elapsed() > interval.saturating_mul(2))
            {
                Some(" REFRESHING  waiting for ActivityWatch…")
            } else {
                None
            };
            if let Some(pending) = pending {
                terminal.draw(|frame| {
                    view.draw(frame);
                    let area = frame.area();
                    let y = area.y.saturating_add(if area.height >= 9 {
                        3
                    } else if area.height > 3 {
                        1
                    } else {
                        0
                    });
                    frame.render_widget(
                        Paragraph::new(pending).style(warning()),
                        Rect {
                            x: area.x,
                            y,
                            width: area.width,
                            height: area.height.min(1),
                        },
                    );
                })?;
            }
            view.refresh(&client);
            deadline = Instant::now()
                .checked_add(interval)
                .context("refresh interval is too large")?;
            refresh_due = false;
        }
        terminal.draw(|frame| view.draw(frame))?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if !event::poll(remaining)? {
            continue;
        }
        match event::read()? {
            Event::Key(key) => match view.key(key) {
                Action::Quit => break,
                Action::Refresh => refresh_due = true,
                Action::None => {}
            },
            Event::Paste(text) if view.searching => view.append_query(&text),
            Event::Resize(_, _) => {}
            _ => {}
        }
    }
    Ok(())
}

fn draw_help(frame: &mut Frame<'_>, area: Rect) {
    let width = area.width.min(64);
    let height = area.height.min(17);
    let popup = Rect {
        x: area.x.saturating_add(area.width.saturating_sub(width) / 2),
        y: area
            .y
            .saturating_add(area.height.saturating_sub(height) / 2),
        width,
        height,
    };
    frame.render_widget(Clear, popup);
    let lines = vec![
        Line::styled("Keyboard", accent().add_modifier(Modifier::BOLD)),
        Line::from("j / k or ↓ / ↑    Select application"),
        Line::from("← / →             Previous / next day"),
        Line::from("t                 Today"),
        Line::from("r                 Refresh now"),
        Line::from("/                 Search applications"),
        Line::from("Enter             Apply search"),
        Line::from("Esc while typing  Clear and leave search"),
        Line::from("Ctrl+U            Clear search input"),
        Line::from("s                 Sort by duration / name"),
        Line::from("?                 Toggle this help"),
        Line::from("q / Esc / Ctrl+C  Quit"),
        Line::styled(
            "STALE retains the last response, including its date.",
            warning(),
        ),
        Line::styled("Bars show application share of active time.", dim()),
        Line::styled(
            "Wide terminals add an hourly timeline, the selected app's titles and a 7-day strip.",
            dim(),
        ),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::bordered()
                    .title(" TaiL help ")
                    .border_style(accent()),
            )
            .wrap(Wrap { trim: false }),
        popup,
    );
}

fn wide(body: Rect) -> bool {
    body.width >= 100 && body.height >= 24
}

fn clip(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(width.saturating_sub(1)).collect();
    clipped.push('…');
    clipped
}

fn seconds(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

fn ratio(value: f64, total: f64) -> f64 {
    if total.is_finite() && total > 0.0 {
        (value / total).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn accent() -> Style {
    Style::default().fg(Color::Cyan)
}

fn warning() -> Style {
    Style::default().fg(Color::Yellow)
}

fn dim() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}
