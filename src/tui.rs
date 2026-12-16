use std::{
    io::{self, IsTerminal, Stdout},
    panic::{self, PanicHookInfo},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Local, NaiveDate, Timelike};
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
    widgets::{Block, Clear, Paragraph, Wrap},
};

use crate::{
    domain::{AppUsage, DayUsage, Snapshot, TitleUsage, format_duration as duration},
    infra::aw::AwClient,
};

type PanicHook = Arc<dyn Fn(&PanicHookInfo<'_>) + Send + Sync + 'static>;

const TITLES_EVERY: Duration = Duration::from_secs(10);
const WEEK_EVERY: Duration = Duration::from_secs(30);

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

    fn refresh(&mut self, client: &AwClient) {
        match client.snapshot(self.date) {
            Ok(snapshot) => {
                let apps_changed = self.snapshot.as_ref().is_none_or(|previous| {
                    previous.apps.len() != snapshot.apps.len()
                        || previous.apps.iter().zip(&snapshot.apps).any(|(old, new)| {
                            old.app != new.app || old.seconds.to_bits() != new.seconds.to_bits()
                        })
                });
                let active_seconds = snapshot.active_seconds;
                self.snapshot = Some(snapshot);
                self.error = None;
                self.last_success = Some(Instant::now());
                if apps_changed {
                    self.reindex();
                }
                self.refresh_details(client, active_seconds);
            }
            Err(error) => {
                // Retain both data and its original date. A failed date change
                // must never relabel yesterday's cached data as today's data.
                self.error = Some(format!("{error:#}"));
            }
        }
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
    fn refresh_details(&mut self, client: &AwClient, active_seconds: f64) {
        if self.details_date != Some(self.date) {
            self.details_date = Some(self.date);
            self.titles = None;
            self.week = None;
        }
        if !wide(self.body) {
            return;
        }
        if let Some(app) = self.selected_app() {
            if self
                .titles
                .as_ref()
                .is_none_or(|(cached, at, _)| cached != app || at.elapsed() >= TITLES_EVERY)
            {
                let fetched = Instant::now();
                let result = client.titles(self.date, app, 8);
                let error = result.as_ref().err().map(|e| format!("{e:#}"));
                self.titles = Some((app.to_owned(), fetched, result.unwrap_or_default()));
                self.titles_error = error;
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
            let result = client.recent_days(self.date, 7, active_seconds);
            self.week_error = result.as_ref().err().map(|e| format!("{e:#}"));
            self.week = Some((fetched, result.unwrap_or_default()));
        } else if let Some((_, days)) = &mut self.week
            && let Some(today) = days.last_mut()
        {
            today.seconds = active_seconds;
        }
    }

    fn selected_app(&self) -> Option<&str> {
        let index = *self.indices.get(self.selected)?;
        Some(&self.snapshot.as_ref()?.apps[index].app)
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
        let body = self.body;
        if wide(body) {
            let timeline_rows = 1 + 24usize.div_ceil(timeline_per_row(body.width)) as u16;
            let [hours, middle, week] = Layout::vertical([
                Constraint::Length(timeline_rows),
                Constraint::Min(0),
                Constraint::Length(3),
            ])
            .areas(body);
            self.draw_timeline(frame, hours);
            let [apps, titles, focus] =
                Layout::horizontal([52, 24, 24].map(Constraint::Percentage)).areas(middle);
            self.draw_apps(frame, apps);
            self.draw_titles(frame, titles);
            self.draw_focus(frame, focus);
            self.draw_week(frame, week);
        } else if body.width >= 90 && body.height >= 6 {
            let [apps, focus] =
                Layout::horizontal([64, 36].map(Constraint::Percentage)).areas(body);
            self.draw_apps(frame, apps);
            self.draw_focus(frame, focus);
        } else if body.height >= 9 {
            let [apps, focus] =
                Layout::vertical([Constraint::Min(4), Constraint::Length(4)]).areas(body);
            self.draw_apps(frame, apps);
            self.draw_focus(frame, focus);
        } else {
            self.draw_apps(frame, body);
        }
        if footer_height > 0 {
            self.draw_footer(frame, chunks[3]);
        }
        if self.help {
            draw_help(frame, area);
        }
    }

    /// htop's summary lines: counters and date on the left, load and host on
    /// the right, then a segmented active/idle meter over the awake span.
    fn draw_header(&self, frame: &mut Frame<'_>, area: Rect) {
        let top = Rect { height: 1, ..area };
        let Some(snapshot) = &self.snapshot else {
            frame.render_widget(Paragraph::new(" TaiL ").style(cyan_bold()), top);
            return;
        };
        let active = seconds(snapshot.active_seconds);
        let idle = seconds(snapshot.idle_seconds);
        let awake = active + idle;
        let since = snapshot
            .since
            .and_then(|secs| DateTime::from_timestamp(secs, 0))
            .map(|time| time.with_timezone(&Local).format("%H:%M").to_string())
            .unwrap_or_else(|| "—".to_owned());
        let left = Line::from(vec![
            Span::styled(
                format!(" TaiL {} ", self.date),
                Style::default().add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("apps:{} since:{since} ", snapshot.apps.len()),
                cyan_bold(),
            ),
            Span::styled(
                format!("focus:{:.0}% ", ratio(active, awake) * 100.0),
                green_bold(),
            ),
        ]);
        let right = Line::from(vec![
            Span::raw(" act "),
            Span::styled(duration(active), green_bold()),
            Span::raw(" idle "),
            Span::styled(duration(idle), blue_bold()),
            Span::raw(format!("  {}", snapshot.host)),
        ]);
        let columns = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(0), Constraint::Length(right.width() as u16)])
            .split(top);
        frame.render_widget(Paragraph::new(left), columns[0]);
        frame.render_widget(Paragraph::new(right).right_aligned(), columns[1]);
        if area.height < 3 {
            return;
        }
        let width = (area.width / 2).clamp(24, 60);
        let label = format!("{}/{}", duration(active), duration(awake));
        let meter = meter(
            "Day",
            &[
                (ratio(active, awake), green()),
                (ratio(idle, awake), blue_bold()),
            ],
            &label,
            width,
        );
        frame.render_widget(
            Paragraph::new(meter),
            Rect {
                y: area.y.saturating_add(1),
                width,
                height: 1,
                x: area.x,
            },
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
            lines.push(Line::styled(format!(" STALE  {age}"), red_bold()));
            lines.push(Line::styled(
                format!(" {error}"),
                Style::default().fg(Color::Red),
            ));
            if let Some(snapshot) = &self.snapshot {
                lines.push(Line::styled(
                    format!(" Cached data: {} · {}", snapshot.date, snapshot.status),
                    yellow_bold(),
                ));
            }
        } else if let Some(snapshot) = &self.snapshot {
            let current_date = self.date == Local::now().date_naive();
            let matches_date = snapshot.date == self.date.to_string();
            let healthy =
                snapshot.status.starts_with("recording") || snapshot.status.starts_with("idle");
            let (label, style) = if !matches_date {
                ("STALE", yellow_bold())
            } else if current_date && healthy {
                ("LIVE", green_bold())
            } else if current_date {
                ("ATTENTION", yellow_bold())
            } else {
                ("HISTORY", cyan_bold())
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
                yellow_bold(),
            ));
        }
        frame.render_widget(Paragraph::new(lines), area);
    }

    /// Application table in htop's process-list style: a black-on-green header
    /// with the sorted column highlighted, selection as black on cyan.
    fn draw_apps(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let inner = panel(frame, area, app_header(area.width, self.sort == Sort::Name));
        if inner.is_empty() {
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
        let peak = snapshot
            .apps
            .iter()
            .map(|app| seconds(app.seconds))
            .fold(0.0, f64::max);
        let total = seconds(snapshot.active_seconds);
        for (row_number, &index) in self
            .indices
            .iter()
            .skip(self.offset)
            .take(available)
            .enumerate()
        {
            let app = &snapshot.apps[index];
            let rank = self.offset + row_number;
            let current = snapshot.current_app.as_deref() == Some(app.app.as_str());
            let row = app_row(
                app,
                rank + 1,
                ratio(seconds(app.seconds), total),
                ratio(seconds(app.seconds), peak),
                inner.width,
                current,
            );
            let row = if rank == self.selected {
                paint(row, selected_style())
            } else {
                row
            };
            frame.render_widget(
                Paragraph::new(row),
                Rect {
                    x: inner.x,
                    y: inner.y.saturating_add(row_number as u16),
                    width: inner.width,
                    height: 1,
                },
            );
        }
    }

    fn draw_titles(&self, frame: &mut Frame<'_>, area: Rect) {
        let app = self.selected_app();
        let title = match app {
            Some(app) => format!(" WINDOW TITLE · {app} "),
            None => " WINDOW TITLE ".to_owned(),
        };
        let inner = panel(frame, area, Line::styled(title, header_style()));
        let message = match (app, &self.titles) {
            (None, _) => Line::styled(" No application selected", dim()),
            (Some(app), Some((cached, _, titles))) if cached == app => {
                if let Some(error) = &self.titles_error {
                    Line::styled(format!(" {error}"), red_bold())
                } else if titles.is_empty() {
                    Line::styled(" No window titles recorded", dim())
                } else {
                    let width = usize::from(inner.width.saturating_sub(7)).max(1);
                    for (row, title) in inner.rows().zip(titles) {
                        let line = Line::from(vec![
                            Span::raw(fit(&title.title, width)),
                            Span::styled(
                                fit(&duration(title.seconds), 6),
                                magnitude(title.seconds),
                            ),
                        ]);
                        frame.render_widget(line, row);
                    }
                    return;
                }
            }
            _ => Line::styled(" Loading…", dim()),
        };
        frame.render_widget(message, inner);
    }

    fn draw_focus(&self, frame: &mut Frame<'_>, area: Rect) {
        let inner = panel(frame, area, Line::styled(" CURRENT FOCUS ", header_style()));
        let Some(snapshot) = &self.snapshot else {
            frame.render_widget(
                Paragraph::new(" Awaiting collector data").style(dim()),
                inner,
            );
            return;
        };
        let mut lines = Vec::new();
        if self.error.is_some() {
            lines.push(Line::styled("STALE · last reported focus", yellow_bold()));
        } else if self.date != Local::now().date_naive() {
            lines.push(Line::styled("Focus reported with this snapshot", dim()));
        }
        lines.push(Line::styled(
            snapshot
                .current_app
                .as_deref()
                .unwrap_or("No focused application reported"),
            green_bold(),
        ));
        lines.push(Line::styled(
            snapshot
                .current_title
                .as_deref()
                .unwrap_or("No window title reported"),
            dim(),
        ));
        if let Some(&index) = self.indices.get(self.selected) {
            let app = &snapshot.apps[index];
            lines.push(Line::default());
            lines.push(Line::styled(app.app.as_str(), cyan_bold()));
            lines.push(Line::from(format!(
                "{} · {:.1}% of active time",
                duration(app.seconds),
                ratio(seconds(app.seconds), seconds(snapshot.active_seconds)) * 100.0
            )));
        }
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
    }

    /// One htop bar meter per hour of the day, wrapped into rows.
    fn draw_timeline(&self, frame: &mut Frame<'_>, area: Rect) {
        let timeline = self.snapshot.as_ref().map_or(&[0.0; 24], |s| &s.timeline);
        let peak = timeline
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .filter(|(_, v)| **v > 0.0);
        let header = match peak {
            Some((hour, value)) => format!(
                " HOURS  active per hour · peak {hour:02}:00 {}",
                duration(*value)
            ),
            None => " HOURS  active per hour".to_owned(),
        };
        let inner = panel(
            frame,
            area,
            Line::styled(header, Style::default().add_modifier(Modifier::BOLD)),
        );
        let now = Local::now();
        let current = (self.date == now.date_naive()).then_some(now.hour() as usize);
        let per_row = timeline_per_row(area.width);
        let max = peak.map_or(0.0, |(_, v)| *v);
        for (cell, (hour, &value)) in meter_cells(inner, per_row).zip(timeline.iter().enumerate()) {
            draw_meter(
                frame,
                cell,
                &format!("{hour:02}"),
                seconds(value),
                max,
                current == Some(hour),
                compact,
            );
        }
    }

    fn draw_week(&self, frame: &mut Frame<'_>, area: Rect) {
        let inner = panel(
            frame,
            area,
            Line::styled(
                " LAST 7 DAYS  active time",
                Style::default().add_modifier(Modifier::BOLD),
            ),
        );
        let Some((_, days)) = &self.week else {
            frame.render_widget(Paragraph::new(" Loading…").style(dim()), inner);
            return;
        };
        if days.is_empty() {
            let message = self.week_error.as_deref().unwrap_or("No daily totals");
            frame.render_widget(Line::styled(format!(" {message}"), red_bold()), inner);
            return;
        }
        let peak = days
            .iter()
            .map(|day| seconds(day.seconds))
            .fold(0.0, f64::max);
        for (cell, day) in meter_cells(inner, days.len()).zip(days) {
            draw_meter(
                frame,
                cell,
                &day.date.format("%a%d").to_string(),
                seconds(day.seconds),
                peak,
                day.date == self.date,
                duration,
            );
        }
    }

    /// htop's function bar: black on cyan, with each key inset in white on black.
    fn draw_footer(&self, frame: &mut Frame<'_>, area: Rect) {
        let keys: &[(&str, &str)] = if area.width < 65 {
            &[
                ("↑↓", "Select"),
                ("←→", "Day"),
                ("/", "Search"),
                ("?", "Help"),
                ("q", "Quit"),
            ]
        } else {
            &[
                ("↑↓", "Select"),
                ("←→", "Day"),
                ("t", "Today"),
                ("r", "Refresh"),
                ("/", "Search"),
                ("s", "Sort"),
                ("?", "Help"),
                ("q", "Quit"),
            ]
        };
        let mut spans = vec![Span::raw(" ")];
        if self.searching {
            spans.push(Span::styled("/", function_key()));
            spans.push(Span::styled(self.query.as_str(), function_key()));
            spans.push(Span::raw("▏  Enter apply · Esc clear "));
        } else {
            for (key, text) in keys {
                spans.push(Span::styled(*key, function_key()));
                spans.push(Span::raw(*text));
                spans.push(Span::raw("  "));
            }
            if !self.query.is_empty() {
                spans.push(Span::raw("search:"));
                spans.push(Span::raw(self.query.as_str()));
                spans.push(Span::raw(" "));
            }
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(selected_style()),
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
pub fn run(client: AwClient, date: NaiveDate, refresh_seconds: u64) -> Result<()> {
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
                        Paragraph::new(pending).style(yellow_bold()),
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
    let height = area.height.min(19);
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
        Line::styled("Keyboard", cyan_bold()),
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
            yellow_bold(),
        ),
        Line::styled(
            "Meters follow htop's default colors: green active, blue idle,",
            dim(),
        ),
        Line::styled(
            "white the current hour/day; bars scale to the longest entry.",
            dim(),
        ),
        Line::styled(
            "Wide terminals add hourly meters, titles and a 7-day strip.",
            dim(),
        ),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::bordered()
                    .title(" TaiL help ")
                    .border_style(cyan_bold()),
            )
            .wrap(Wrap { trim: false }),
        popup,
    );
}

fn wide(body: Rect) -> bool {
    body.width >= 100 && body.height >= 24
}

/// Hour meters per row: eight from 120 columns, six from 100, four otherwise.
fn timeline_per_row(width: u16) -> usize {
    if width >= 120 {
        8
    } else if width >= 100 {
        6
    } else {
        4
    }
}

/// Column widths of the application table: rank, name, share, time, bar.
fn app_columns(width: u16) -> (usize, usize, Option<usize>, usize, usize) {
    let width = usize::from(width);
    if width >= 70 {
        (3, width - 3 - 7 - 7 - 10, Some(7), 7, 10)
    } else if width >= 40 {
        (3, width - 3 - 7, None, 7, 0)
    } else {
        (0, width.saturating_sub(6), None, 6, 0)
    }
}

fn app_header(width: u16, by_name: bool) -> Line<'static> {
    let (rank, name, share, time, bar) = app_columns(width);
    let (highlight, plain) = (header_sorted(), header_style());
    let (name_style, time_style) = if by_name {
        (highlight, plain)
    } else {
        (plain, highlight)
    };
    let mut cells = Vec::new();
    if rank > 0 {
        cells.push(Span::styled(fit("#", rank), plain));
    }
    cells.push(Span::styled(fit("APPLICATION", name), name_style));
    if let Some(share) = share {
        cells.push(Span::styled(fit("SHARE", share), plain));
    }
    cells.push(Span::styled(fit("TIME+", time), time_style));
    if bar > 0 {
        cells.push(Span::styled(" ".repeat(bar), plain));
    }
    Line::from(cells)
}

fn app_row(
    app: &AppUsage,
    rank: usize,
    share: f64,
    fill: f64,
    width: u16,
    current: bool,
) -> Line<'static> {
    let (rank_width, name_width, share_width, time_width, bar) = app_columns(width);
    let mut cells = Vec::new();
    if rank_width > 0 {
        cells.push(Span::styled(fit(&rank.to_string(), rank_width), dim()));
    }
    cells.push(Span::styled(
        fit(&app.app, name_width),
        if current {
            green_bold()
        } else {
            Style::default()
        },
    ));
    if let Some(share_width) = share_width {
        cells.push(Span::styled(
            fit(&format!("{:.1}%", share * 100.0), share_width),
            cyan(),
        ));
    }
    cells.push(Span::styled(
        fit(&duration(app.seconds), time_width),
        magnitude(app.seconds),
    ));
    if bar > 0 {
        cells.extend(meter("", &[(fill, green())], "", bar as u16).spans);
    }
    Line::from(cells)
}

/// htop colors magnitudes: cyan below an hour, green from one hour up.
fn magnitude(value: f64) -> Style {
    if value >= 3600.0 { green() } else { cyan() }
}

fn panel(frame: &mut Frame<'_>, area: Rect, header: Line<'_>) -> Rect {
    if area.is_empty() {
        return area;
    }
    frame.render_widget(header, Rect { height: 1, ..area });
    Rect {
        y: area.y + 1,
        height: area.height - 1,
        ..area
    }
}

fn meter_cells(area: Rect, columns: usize) -> impl Iterator<Item = Rect> {
    let width = area.width / columns as u16;
    area.rows().flat_map(move |row| {
        (0..columns).map(move |col| Rect {
            x: row.x + col as u16 * width,
            width,
            ..row
        })
    })
}

fn draw_meter(
    frame: &mut Frame<'_>,
    cell: Rect,
    caption: &str,
    value: f64,
    peak: f64,
    current: bool,
    format: fn(f64) -> String,
) {
    let fill = if current { white_bold() } else { green() };
    let label = if value > 0.0 {
        format(value)
    } else {
        String::new()
    };
    let mut line = meter(
        caption,
        &[(ratio(value, peak), fill)],
        &label,
        cell.width.saturating_sub(1),
    );
    if current {
        line.spans[0].style = fill;
    }
    frame.render_widget(line, cell);
}

/// htop-style meter: caption, `[` fill `]`, and a right-aligned label drawn
/// over the bar.
fn meter<'a>(caption: &'a str, segments: &[(f64, Style)], label: &'a str, width: u16) -> Line<'a> {
    let width = usize::from(width);
    let caption = &caption[..caption
        .char_indices()
        .nth(width.saturating_sub(3))
        .map_or(caption.len(), |(i, _)| i)];
    let inner = width.saturating_sub(caption.chars().count() + 2);
    let border = Style::default().add_modifier(Modifier::BOLD);
    let mut spans = Vec::with_capacity(segments.len() + 5);
    spans.push(Span::styled(caption, cyan()));
    if inner == 0 {
        return Line::from(spans);
    }
    spans.push(Span::styled("[", border));
    let start = label
        .char_indices()
        .rev()
        .nth(inner - 1)
        .map_or(0, |(i, _)| i);
    let label = &label[start..];
    let room = inner - label.chars().count();
    let mut edge = 0.0;
    let mut filled = 0;
    for &(share, style) in segments {
        edge += share;
        // Fill cells whose midpoint lies strictly before the segment boundary.
        let end = ((edge * inner as f64 - 0.5).ceil() as usize).min(room.saturating_sub(1));
        if end > filled {
            spans.push(Span::styled("|".repeat(end - filled), style));
            filled = end;
        }
    }
    if room > filled {
        spans.push(Span::raw(" ".repeat(room - filled)));
    }
    spans.push(Span::styled(label, cyan_bold()));
    spans.push(Span::styled("]", border));
    Line::from(spans)
}

/// Overrides every span, for selection rows.
fn paint(mut line: Line<'static>, style: Style) -> Line<'static> {
    for span in &mut line.spans {
        span.style = style;
    }
    line
}

/// Minutes-only label for hour meters.
fn compact(seconds: f64) -> String {
    if seconds < 60.0 {
        format!("{}s", seconds.floor() as u64)
    } else {
        format!("{}m", (seconds / 60.0).round() as u64)
    }
}

fn clip(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(width.saturating_sub(1)).collect();
    clipped.push('…');
    clipped
}

/// Clips and pads to an exact character width.
fn fit(text: &str, width: usize) -> String {
    let mut fitted = clip(text, width);
    let padding = width.saturating_sub(fitted.chars().count());
    fitted.extend(std::iter::repeat_n(' ', padding));
    fitted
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

fn green() -> Style {
    Style::default().fg(Color::Green)
}

fn green_bold() -> Style {
    green().add_modifier(Modifier::BOLD)
}

fn blue_bold() -> Style {
    Style::default()
        .fg(Color::Blue)
        .add_modifier(Modifier::BOLD)
}

fn cyan() -> Style {
    Style::default().fg(Color::Cyan)
}

fn cyan_bold() -> Style {
    cyan().add_modifier(Modifier::BOLD)
}

fn white_bold() -> Style {
    Style::default()
        .fg(Color::White)
        .add_modifier(Modifier::BOLD)
}

fn red_bold() -> Style {
    Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
}

fn yellow_bold() -> Style {
    Style::default()
        .fg(Color::Yellow)
        .add_modifier(Modifier::BOLD)
}

/// htop PANEL_HEADER_*: black on green, sorted column inverted to white.
fn header_style() -> Style {
    Style::default().fg(Color::Black).bg(Color::Green)
}

fn header_sorted() -> Style {
    header_style().fg(Color::White).add_modifier(Modifier::BOLD)
}

/// htop PANEL_SELECTION_FOCUS: black on cyan.
fn selected_style() -> Style {
    Style::default().fg(Color::Black).bg(Color::Cyan)
}

fn function_key() -> Style {
    Style::default()
        .fg(Color::White)
        .bg(Color::Black)
        .add_modifier(Modifier::BOLD)
}

fn dim() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;

    #[test]
    fn meter_preserves_segment_boundaries_and_clips_labels_from_left() {
        assert_eq!(
            meter("", &[(0.25, green())], "", 12).to_string(),
            "[||        ]"
        );
        assert_eq!(
            meter("", &[(1.0, green())], "12m34s", 5).to_string(),
            "[34s]"
        );
    }
    #[test]
    fn meter_and_header_paint_styles() {
        let backend = TestBackend::new(40, 3);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| {
                let line = meter("Day", &[(0.25, green()), (0.25, blue_bold())], "1h/4h", 20);
                frame.render_widget(Paragraph::new(line), Rect::new(0, 0, 20, 1));
                frame.render_widget(
                    Paragraph::new(app_header(40, false)),
                    Rect::new(0, 1, 40, 1),
                );
                frame.render_widget(
                    Paragraph::new(Line::styled(" q ", function_key())),
                    Rect::new(0, 2, 3, 1),
                );
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        let cell = |x: u16, y: u16| buf[(x, y)].clone();
        assert_eq!(cell(0, 0).symbol(), "D");
        assert_eq!(cell(0, 0).fg, Color::Cyan);
        assert_eq!(cell(3, 0).symbol(), "[");
        assert_eq!(cell(4, 0).symbol(), "|");
        assert_eq!(cell(4, 0).fg, Color::Green);
        assert_eq!(cell(9, 0).fg, Color::Blue);
        assert_eq!(cell(14, 0).symbol(), "1");
        assert_eq!(cell(14, 0).fg, Color::Cyan);
        assert_eq!(cell(19, 0).symbol(), "]");
        assert_eq!(cell(0, 1).symbol(), "#");
        assert_eq!(cell(0, 1).bg, Color::Green);
        assert_eq!(cell(0, 1).fg, Color::Black);
        assert_eq!(cell(35, 1).bg, Color::Green);
        assert_eq!(cell(35, 1).fg, Color::White);
        assert_eq!(cell(0, 2).bg, Color::Black);
        assert_eq!(cell(0, 2).fg, Color::White);
    }
}
