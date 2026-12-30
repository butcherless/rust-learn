//! Draws an [`App`]: the input panel and the grouped report side by side (stacked on narrow
//! terminals), the forecast below them when the terminal is tall enough, then the disclaimer and
//! the help line. When the whole report does not fit, a compact one starts with the total. It only
//! reads the state.

use std::iter::once;
use std::slice;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Cell, Padding, Paragraph, Row, Table, Wrap};

use crate::domain::{Dismissal, Report, milestone, months_later, thousands};
use crate::report::{
    Concept, DISCLAIMER, FORECAST_YEARS, GOOD_LUCK, GROUPS, MILESTONE_MONTHS, MILESTONE_STEP,
    horizon,
};
use crate::sequence::{Cycle, separated};
use crate::tui::app::{App, Field, FieldValue};

const ORANGE: Color = Color::Rgb(255, 165, 0);
const PADDING: Padding = Padding::new(2, 2, 1, 1);
/// Below this width the panels are stacked.
const SIDE_BY_SIDE_MIN_WIDTH: u16 = 76;
/// The value column's width, unless a value needs more.
const MIN_VALUE_WIDTH: usize = 12;
const FOCUS_MARKER: &str = "▶ ";
const INDENT: &str = "  ";
const CURSOR: &str = "▏";
const RULE: &str =
    "────────────────────────────────────────────────────────────────────────────────";
const EARNED: &str = "█";
const GROWTH: &str = "░";
const GAP: &str = "  ";
const DATE_WIDTH: usize = 10;
const HORIZON_WIDTH: usize = 3;
const TRACK: &str = "─";
const TRACK_START: &str = "├";
const TRACK_END: &str = "┤";
const MARKER: &str = "●";
/// Month name and day, such as `Dec-11`: the heading gives the year.
const MILESTONE_DATE: &str = "%b-%d";
/// A blank line, the heading, the timeline, the dates and the amounts.
const MILESTONE_ROWS: usize = 5;
/// Replaces the good wishes on the compact report's border.
const COMPACT_HINT: &str = "Enlarge the terminal for the full report";
/// The compact report's borders and its total.
const COMPACT_MIN_HEIGHT: u16 = 3;
const HELP: &str = "Tab/↓ next · Shift+Tab/↑ previous · ←/→ change type · Del clear · Esc/q quit";

/// Draws `app` on the whole frame.
pub fn draw(app: &App, frame: &mut Frame) {
    let area = frame.area();
    let side_by_side = area.width >= SIDE_BY_SIDE_MIN_WIDTH;
    let main_height = if side_by_side {
        // Never more than what the footer and the help line leave.
        Constraint::Length(report_height().min(area.height.saturating_sub(2)))
    } else {
        Constraint::Fill(1)
    };
    let main_needed = if side_by_side {
        report_height()
    } else {
        input_height() + report_height()
    };
    // Shown only when it fits with the panels, the footer and the help line, with the milestones
    // if they fit too.
    let fits = |milestone_rows| area.height >= main_needed + forecast_height(milestone_rows) + 2;
    let milestone_rows = app.milestones().map_or(0, |_| MILESTONE_ROWS);
    let milestone_rows = if fits(milestone_rows) {
        milestone_rows
    } else {
        0
    };
    let forecast_rows = if fits(milestone_rows) {
        forecast_height(milestone_rows)
    } else {
        0
    };
    let [main, forecast_area, footer, help, _] = Layout::vertical([
        main_height,
        Constraint::Length(forecast_rows),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(0),
    ])
    .areas(area);
    let [input_area, report_area] = if side_by_side {
        Layout::horizontal([Constraint::Length(input_width()), Constraint::Fill(1)])
            .spacing(1)
            .areas(main)
    } else {
        // The report keeps room for its total, even if the input panel has to shrink.
        let input = input_height().min(main.height.saturating_sub(COMPACT_MIN_HEIGHT));
        Layout::vertical([Constraint::Length(input), Constraint::Fill(1)]).areas(main)
    };

    frame.render_widget(
        Paragraph::new(input_lines(app)).block(panel(" Input ", Color::Cyan)),
        input_area,
    );
    let compact = report_area.height < report_height();
    let report_block = report_panel(compact);
    match app.report() {
        Ok(report) if compact => {
            frame.render_widget(compact_table(&report).block(report_block), report_area);
        }
        Ok(report) => frame.render_widget(report_table(&report).block(report_block), report_area),
        Err(error) => frame.render_widget(
            Paragraph::new(Line::from(format!("⚠ {error}")).red().bold())
                .wrap(Wrap { trim: true })
                .block(report_block),
            report_area,
        ),
    }
    if forecast_rows > 0 {
        draw_forecast(app, frame, forecast_area, milestone_rows > 0);
    }
    [(DISCLAIMER, footer), (HELP, help)]
        .into_iter()
        .for_each(|(text, area)| {
            frame.render_widget(Line::from(format!(" {text}")).dark_gray(), area);
        });
}

/// Every field's lines, with a blank line between fields.
fn input_lines(app: &App) -> Vec<Line<'static>> {
    let fields = Field::ALL
        .iter()
        .map(|&field| field_lines(field, app.value(field), field == app.focus()));
    separated(fields, Line::default).collect()
}

/// A field's label line and value line. The focused field is yellow, with a marker and a cursor.
fn field_lines(field: Field, value: FieldValue, focused: bool) -> [Line<'static>; 2] {
    let value = match value {
        FieldValue::Text(text) if focused => format!("{text}{CURSOR}"),
        FieldValue::Text(text) => text.to_owned(),
        FieldValue::Choice(dismissal) => choice_text(dismissal),
    };
    let marker = if focused { FOCUS_MARKER } else { INDENT };
    let label = Line::from(format!("{marker}{}", field.label()));
    let value = Line::from(format!("{INDENT}{value}"));
    if focused {
        [label.yellow().bold(), value.yellow().bold()]
    } else {
        [label.gray(), value]
    }
}

fn choice_text(dismissal: Dismissal) -> String {
    format!("◀ {dismissal} ▶")
}

/// The report's panel. The compact one has no vertical padding, and says how to see the rest.
fn report_panel(compact: bool) -> Block<'static> {
    let block = panel(" Report ", Color::Green);
    if compact {
        block
            .padding(Padding::horizontal(PADDING.left))
            .title_bottom(Line::from(format!(" {COMPACT_HINT} ")).yellow())
    } else {
        block.title_bottom(Line::from(format!(" {GOOD_LUCK} ")).green().right_aligned())
    }
}

/// The total first, then as many concepts as fit, for a panel too short for [`report_table`].
fn compact_table(report: &Report) -> Table<'static> {
    let concepts = GROUPS
        .iter()
        .flat_map(|group| group.concepts)
        .map(|concept| concept_row(*concept, report));
    let rows: Vec<Row> = once(total_row(report)).chain(concepts).collect();
    Table::new(rows, columns(report))
}

/// The grouped report: a header, each group under an orange heading, and the total.
fn report_table(report: &Report) -> Table<'static> {
    let rule = || Row::new([RULE, RULE]).dark_gray();
    let groups = GROUPS.iter().map(|group| {
        let heading = Row::new([group.title]).style(Style::new().fg(ORANGE).bold());
        let items = group
            .concepts
            .iter()
            .map(move |concept| concept_row(*concept, report));
        once(heading).chain(items)
    });
    let rows: Vec<Row> = once(rule())
        .chain(separated(groups, || Row::new([""; 2])))
        .chain([rule(), total_row(report)])
        .collect();
    Table::new(rows, columns(report)).header(
        Row::new([Cell::from("Concept"), value_cell("Value".to_owned())])
            .gray()
            .bold(),
    )
}

/// The table's columns: the concepts, and the values as wide as the longest one.
fn columns(report: &Report) -> [Constraint; 2] {
    let concepts = GROUPS.iter().flat_map(|group| group.concepts);
    let width = value_width(
        concepts.chain(once(&Concept::Total)),
        slice::from_ref(report),
    );
    [Constraint::Fill(1), Constraint::Length(to_u16(width))]
}

fn concept_row(concept: Concept, report: &Report) -> Row<'static> {
    Row::new([
        Cell::from(format!("{INDENT}{}", concept.label())),
        value_cell(concept.value(report)).cyan(),
    ])
}

fn total_row(report: &Report) -> Row<'static> {
    Row::new([
        Cell::from(Concept::Total.label()).bold(),
        value_cell(Concept::Total.value(report)).green().bold(),
    ])
}

/// The columns that the longest value of `concepts` in `reports` takes, [`MIN_VALUE_WIDTH`] at
/// least. A narrower column would cut a value's digits and show another number.
fn value_width<'a>(concepts: impl Iterator<Item = &'a Concept>, reports: &[Report]) -> usize {
    concepts
        .flat_map(|concept| reports.iter().map(|report| concept.value(report)))
        .map(|value| value.chars().count())
        .fold(MIN_VALUE_WIDTH, usize::max)
}

fn value_cell(text: String) -> Cell<'static> {
    Cell::from(Line::from(text).right_aligned())
}

/// The forecast panel: one stacked bar per anniversary, then the milestones when
/// `with_milestones`, or a hint when the input is invalid.
fn draw_forecast(app: &App, frame: &mut Frame, area: ratatui::layout::Rect, with_milestones: bool) {
    let title = format!(" Forecast · next {FORECAST_YEARS} years ");
    let block = panel(&title, ORANGE);
    let width = usize::from(block.inner(area).width);
    let milestones = || {
        app.milestones()
            .ok()
            .filter(|_| with_milestones)
            .unwrap_or_default()
    };
    let lines = app.forecast().map_or_else(
        |_| vec![Line::from("Fix the input to see the forecast").dark_gray()],
        |reports| {
            let milestone_lines = reports
                .first()
                .filter(|_| with_milestones)
                .map(|today| milestone_lines(today, &milestones(), width))
                .unwrap_or_default();
            [forecast_lines(&reports, width), milestone_lines].concat()
        },
    );
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

/// A line per report with its date, horizon, bar and total, then the legend. Each bar is the
/// total scaled to the largest one: the part earned today in solid green, the growth shaded cyan.
fn forecast_lines(reports: &[Report], width: usize) -> Vec<Line<'static>> {
    let value_width = value_width(once(&Concept::Total), reports);
    let bar_width = bar_width(width, value_width);
    let max = reports.iter().map(|r| r.total).fold(0.0, f64::max);
    let earned = reports
        .first()
        .map_or(0, |today| bar_cells(today.total, max, bar_width));
    let bars = reports.iter().enumerate().map(|(years, report)| {
        let cells = bar_cells(report.total, max, bar_width);
        let solid = earned.min(cells);
        // Today's row is what is earned now: its total is green and bold like the report's
        // total, and the forecast rows are cyan.
        let (horizon_style, value_style) = if years == 0 {
            (Style::new().fg(ORANGE).bold(), Style::new().green().bold())
        } else {
            (Style::new().gray(), Style::new().cyan())
        };
        Line::from(vec![
            Span::from(Concept::CurrentDate.value(report)).gray(),
            Span::raw(GAP),
            Span::styled(format!("{:<HORIZON_WIDTH$}", horizon(years)), horizon_style),
            Span::raw(GAP),
            Span::from(EARNED.repeat(solid)).green(),
            Span::from(GROWTH.repeat(cells - solid)).cyan(),
            Span::raw(" ".repeat(bar_width - cells)),
            Span::raw(GAP),
            Span::styled(
                format!("{:>value_width$}", Concept::Total.value(report)),
                value_style,
            ),
        ])
    });
    let legend = Line::from(vec![
        Span::raw(" ".repeat(DATE_WIDTH + HORIZON_WIDTH + 2 * GAP.len())),
        Span::from(EARNED.repeat(3)).green(),
        Span::from(" earned today   ").gray(),
        Span::from(GROWTH.repeat(3)).cyan(),
        Span::from(" forecast growth").gray(),
    ]);
    bars.chain(once(legend)).collect()
}

/// A milestone on the timeline: its column and labels.
struct Point {
    column: usize,
    date: String,
    amount: String,
}

impl Point {
    /// The columns its labels take, the wider of both.
    fn width(&self) -> usize {
        self.date.chars().count().max(self.amount.chars().count())
    }
}

/// A blank line, a heading with the year covered, then a timeline of that year with a dot per
/// milestone, and below each dot its date and the amount reached; or a note when there is none.
/// A label that would overlap the previous one is left out, but its dot stays.
fn milestone_lines(today: &Report, milestones: &[Report], width: usize) -> Vec<Line<'static>> {
    let start = today.input.current_date;
    let end = months_later(start, MILESTONE_MONTHS).unwrap_or(start);
    let step = thousands(MILESTONE_STEP, 0);
    let heading = Line::from(format!("Next {step} milestones · {start} → {end}"))
        .style(Style::new().fg(ORANGE).bold());
    if milestones.is_empty() {
        let none = Line::from(format!("No new {step} within a year")).dark_gray();
        return vec![Line::default(), heading, none];
    }
    let last = width.saturating_sub(1);
    let span = f64::from((end - start).get_days().max(1));
    let points: Vec<Point> = milestones
        .iter()
        .map(|report| Point {
            column: bar_cells(
                f64::from((report.input.current_date - start).get_days()),
                span,
                last,
            ),
            date: report
                .input
                .current_date
                .strftime(MILESTONE_DATE)
                .to_string(),
            amount: thousands(milestone(report, MILESTONE_STEP), 0),
        })
        .collect();
    let track = (0..width)
        .map(|column| {
            if points.iter().any(|point| point.column == column) {
                Span::from(MARKER).cyan().bold()
            } else if column == 0 {
                Span::from(TRACK_START).dark_gray()
            } else if column == last {
                Span::from(TRACK_END).dark_gray()
            } else {
                Span::from(TRACK).dark_gray()
            }
        })
        .collect::<Vec<_>>();
    let labels = label_columns(&points, width);
    let row = |text: fn(&Point) -> &str, style: Style| {
        let spans = labels
            .iter()
            .scan(0, |cursor, &(point, column)| {
                let text = text(point);
                let gap = Span::raw(" ".repeat(column.saturating_sub(*cursor)));
                *cursor = column + text.chars().count();
                Some([gap, Span::styled(text.to_owned(), style)])
            })
            .flatten()
            .collect::<Vec<_>>();
        Line::from(spans)
    };
    vec![
        Line::default(),
        heading,
        Line::from(track),
        row(|point| &point.date, Style::new().gray()),
        row(|point| &point.amount, Style::new().cyan()),
    ]
}

/// Where each label that fits starts: under its dot, moved left if it would pass the right edge,
/// and a column apart from the previous label. The last label always shows, so the first and the
/// last milestones keep their dates.
fn label_columns(points: &[Point], width: usize) -> Vec<(&Point, usize)> {
    let start = |point: &Point| point.column.min(width.saturating_sub(point.width()));
    let Some((last, rest)) = points.split_last() else {
        return Vec::new();
    };
    let last_start = start(last);
    rest.iter()
        .scan(0, |free, point| {
            let column = start(point);
            let fits = column >= *free && column + point.width() < last_start;
            if fits {
                *free = column + point.width() + 1;
            }
            Some(fits.then_some((point, column)))
        })
        .flatten()
        .chain(once((last, last_start)))
        .collect()
}

/// The columns left for a bar or a track after the date, the horizon and the value.
fn bar_width(width: usize, value_width: usize) -> usize {
    width.saturating_sub(DATE_WIDTH + HORIZON_WIDTH + value_width + 3 * GAP.len())
}

/// How many of `width` cells show `value` on a scale where `max` fills them all.
fn bar_cells(value: f64, max: f64, width: usize) -> usize {
    if max > 0.0 {
        ((value / max * width as f64).round() as usize).min(width)
    } else {
        0
    }
}

/// A rounded panel with a bold title, a colored border, and space between border and content.
fn panel(title: &str, border: Color) -> Block<'_> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(border))
        .title(title.bold().white())
        .padding(PADDING)
}

fn to_u16(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

/// A panel's size for content of `width` columns and `height` rows: borders and padding added.
fn panel_size(width: usize, height: usize) -> (u16, u16) {
    (
        to_u16(width + 2 + usize::from(PADDING.left + PADDING.right)),
        to_u16(height + 2 + usize::from(PADDING.top + PADDING.bottom)),
    )
}

/// Fits the widest dismissal choice, which is wider than every label and text field.
fn input_width() -> u16 {
    let widest = Dismissal::ALL
        .iter()
        .flat_map(|&dismissal| field_lines(Field::Dismissal, FieldValue::Choice(dismissal), true))
        .map(|line| line.width())
        .max()
        .unwrap_or(0);
    panel_size(widest, 0).0
}

/// Two lines per field and a blank line between fields.
fn input_height() -> u16 {
    panel_size(0, Field::ALL.len() * 3 - 1).1
}

/// A line per forecast point, the legend, and `milestone_rows`.
fn forecast_height(milestone_rows: usize) -> u16 {
    panel_size(0, FORECAST_YEARS + 2 + milestone_rows).1
}

/// The table: header and rule, each group's heading and rows, spacers between groups, then a
/// rule and the total.
fn report_height() -> u16 {
    let groups: usize = GROUPS.iter().map(|group| 1 + group.concepts.len()).sum();
    panel_size(0, 2 + groups + GROUPS.len() - 1 + 2).1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Input;
    use crate::domain::fixtures::{date, reference_input};
    use crate::tui::app::Message;
    use crate::tui::app::fixtures::{app, apply};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn screen(app: &App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test backend");
        terminal.draw(|frame| draw(app, frame)).expect("draw");
        let buffer = terminal.backend().buffer();
        buffer
            .content()
            .chunks(usize::from(buffer.area.width))
            .map(|line| line.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn assert_shows(text: &str, expected: &[&str]) {
        expected
            .iter()
            .for_each(|part| assert!(text.contains(part), "missing {part:?}\n{text}"));
    }

    #[test]
    fn shows_the_reference_report_grouped() {
        assert_shows(
            &screen(&app(), 80, 24),
            &[
                "Concept",
                "SALARY",
                "53,000",
                "145.21",
                "PERIOD",
                "2021-10-11",
                "2026-11-07",
                "5y 1m",
                "SEVERANCE",
                "33",
                "Days of salary",
                "167.75",
                "TOTAL SEVERANCE PAY",
                "24,358",
                GOOD_LUCK,
                DISCLAIMER,
            ],
        );
    }

    #[test]
    fn the_largest_pay_that_can_be_typed_shows_whole() {
        let app = App::from(Input {
            annual_pay: 999_999_999_999.0,
            initial_date: date(2000, 1, 1),
            ..reference_input()
        });
        // At the cap: 720 days of salary, today and in every forecast year.
        let total = "1,972,602,739,724";
        [(SIDE_BY_SIDE_MIN_WIDTH, 33), (60, 48)]
            .into_iter()
            .for_each(|(width, height)| {
                let text = screen(&app, width, height);
                assert_shows(&text, &[" 999,999,999,999 ", " 2,739,726,027.39 "]);
                assert_eq!(
                    text.matches(&format!(" {total} ")).count(),
                    1 + 1 + FORECAST_YEARS,
                    "the report's total and one per forecast bar\n{text}"
                );
            });
    }

    #[test]
    fn panels_are_side_by_side_when_wide_and_stacked_when_narrow() {
        let titles_on_one_row = |text: &str| {
            text.lines()
                .any(|line| line.contains(" Input ") && line.contains(" Report "))
        };
        assert!(titles_on_one_row(&screen(&app(), 80, 24)));
        let narrow = screen(&app(), 60, 40);
        assert!(!titles_on_one_row(&narrow), "{narrow}");
        assert_shows(&narrow, &["24,358"]);
    }

    #[test]
    fn the_total_shows_on_short_terminals_with_a_hint() {
        [(70, 24), (70, 18), (60, 10), (80, 21), (80, 16), (76, 10)]
            .into_iter()
            .for_each(|(width, height)| {
                let text = screen(&app(), width, height);
                assert_shows(
                    &text,
                    &[
                        "TOTAL SEVERANCE PAY",
                        "24,358",
                        COMPACT_HINT,
                        "Disclaimer",
                        "Tab/↓",
                    ],
                );
            });
        [(70, 37), (80, 22)]
            .into_iter()
            .for_each(|(width, height)| {
                let text = screen(&app(), width, height);
                assert_shows(&text, &["TOTAL SEVERANCE PAY", GOOD_LUCK]);
                assert!(!text.contains(COMPACT_HINT), "{text}");
            });
    }

    #[test]
    fn the_compact_report_shows_the_concepts_that_fit() {
        let text = screen(&app(), 70, 24);
        assert_shows(&text, &["Annual pay", "145.21", "2026-11-07"]);
        assert!(!text.contains("Days of salary"), "{text}");
    }

    #[test]
    fn marks_the_focused_field() {
        let text = screen(&apply(app(), &[Message::NextField]), 80, 24);
        assert_shows(&text, &["▶ Type of dismissal", "  Annual pay", "53000 "]);
    }

    #[test]
    fn every_dismissal_fits_the_input_panel() {
        Dismissal::ALL.iter().for_each(|&dismissal| {
            let app = App::from(Input {
                dismissal,
                ..reference_input()
            });
            assert_shows(&screen(&app, 80, 24), &[&choice_text(dismissal)]);
        });
    }

    #[test]
    fn shows_errors_instead_of_the_report() {
        let text = screen(&apply(app(), &[Message::Clear]), 120, 24);
        assert_shows(&text, &["⚠ annual pay is not a number"]);
        assert!(!text.contains("TOTAL"), "{text}");
    }

    #[test]
    fn panel_sizes_follow_the_content() {
        assert_eq!(
            (
                input_width(),
                input_height(),
                report_height(),
                forecast_height(0),
                forecast_height(MILESTONE_ROWS)
            ),
            (31, 15, 20, 11, 16)
        );
    }

    #[test]
    fn forecast_shows_when_the_terminal_is_tall_enough() {
        let tall = screen(&app(), 80, 33);
        assert_shows(
            &tall,
            &[
                "Forecast · next 5 years",
                "2026-11-07  now",
                "2031-10-11  +5y",
                "24,358",
                "29,150",
                "33,942",
                "38,734",
                "43,525",
                "48,317",
                "earned today",
                "forecast growth",
                DISCLAIMER,
            ],
        );
        assert!(!screen(&app(), 80, 32).contains("Forecast"));
        let stacked = screen(&app(), 60, 50);
        assert_shows(&stacked, &["Forecast", "48,317"]);
    }

    #[test]
    fn milestones_show_below_the_forecast_when_they_fit() {
        let tall = screen(&app(), 80, 38);
        assert_shows(
            &tall,
            &[
                "Next 1,000 milestones · 2026-11-07 → 2027-11-07",
                "Dec-11",
                "25,000",
                "Oct-11",
                "29,000",
            ],
        );
        let short = screen(&app(), 80, 37);
        assert_shows(&short, &["Forecast", "48,317"]);
        assert!(!short.contains("milestones"), "{short}");
    }

    #[test]
    fn milestones_sit_on_one_timeline() {
        let today = app().report().expect("valid input");
        let milestones = app().milestones().expect("valid input");
        let lines: Vec<_> = milestone_lines(&today, &milestones, 74)
            .iter()
            .map(ToString::to_string)
            .collect();
        // 74 columns for 365 days: 2026-12-11 is 34 days after 2026-11-07, at column 7.
        let expected = [
            "",
            "Next 1,000 milestones · 2026-11-07 → 2027-11-07",
            "├──────●─────────────────●───────────●─────────────────●────────────●────┤",
            "       Dec-11            Mar-11      May-11            Aug-11       Oct-11",
            "       25,000            26,000      27,000            28,000       29,000",
        ];
        assert_eq!(lines, expected);
    }

    #[test]
    fn milestone_labels_never_overlap() {
        let point = |column: usize, date: &str| Point {
            column,
            date: date.to_owned(),
            amount: "100,000".to_owned(),
        };
        let points = [
            point(2, "01-01"),
            point(5, "02-01"),
            point(10, "03-01"),
            point(14, "04-01"),
            point(19, "05-01"),
        ];
        let columns: Vec<_> = label_columns(&points, 20)
            .iter()
            .map(|(point, column)| (point.date.as_str(), *column))
            .collect();
        assert_eq!(
            columns,
            [("01-01", 2), ("05-01", 13)],
            "02-01 overlaps 01-01, and 03-01 the last label, which moves left to fit and wins"
        );
        assert!(label_columns(&[], 20).is_empty());
    }

    #[test]
    fn milestones_note_when_there_is_none() {
        let today = app().report().expect("valid input");
        let lines = milestone_lines(&today, &[], 74);
        let texts: Vec<_> = lines.iter().map(ToString::to_string).collect();
        assert_eq!(texts[2], "No new 1,000 within a year");
        assert_eq!(texts.len(), 3, "the note takes the timeline's place");
    }

    #[test]
    fn forecast_asks_to_fix_invalid_input() {
        let text = screen(&apply(app(), &[Message::Clear]), 120, 40);
        assert_shows(&text, &["Fix the input to see the forecast"]);
    }

    #[test]
    fn forecast_bars_stack_earned_and_growth() {
        let reports = app().forecast().expect("valid input");
        let counts: Vec<_> = forecast_lines(&reports, 74)
            .iter()
            .take(reports.len())
            .map(|line| {
                let text = line.to_string();
                (text.matches(EARNED).count(), text.matches(GROWTH).count())
            })
            .collect();
        // 74 columns leave 43 for the bars; today's 24,358 of 48,317 is 22 of them.
        assert_eq!(
            counts,
            [(22, 0), (22, 4), (22, 8), (22, 12), (22, 17), (22, 21)]
        );
    }

    #[test]
    fn scales_bars() {
        [
            (0.0, 10.0, 10, 0),
            (5.0, 10.0, 10, 5),
            (10.0, 10.0, 10, 10),
            (11.0, 10.0, 10, 10),
            (5.0, 0.0, 10, 0),
        ]
        .into_iter()
        .for_each(|(value, max, width, cells)| {
            assert_eq!(bar_cells(value, max, width), cells, "{value}/{max}");
        });
    }
}
