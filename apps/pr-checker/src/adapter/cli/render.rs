//! Renders project reports as a colored comfy-table.

use std::io::{self, ErrorKind, Write};

use comfy_table::presets::UTF8_FULL_CONDENSED;
use comfy_table::{Cell, Color, Row, Table};

use crate::adapter::view::{DisplayRow, HEADER, ORANGE, RowKind, rows};
use crate::service::ProjectReport;

/// Writes the table to `out`. A reader that stops early, such as `head` or a pager closed before
/// the end, is a normal end and not an error, unlike with `println!`, which panics.
pub fn print(out: &mut impl Write, reports: &[ProjectReport]) -> io::Result<()> {
    match writeln!(out, "{}", render(reports)).and_then(|()| out.flush()) {
        Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

/// Builds the table. Styling is dropped when stdout is not a TTY.
pub fn render(reports: &[ProjectReport]) -> Table {
    let mut table = Table::new();
    table
        .load_style(UTF8_FULL_CONDENSED.with_rounded_corners())
        .set_header(HEADER)
        .add_rows(rows(reports).into_iter().map(table_row));
    table
}

fn table_row(row: DisplayRow) -> Row {
    let color = color(row.kind);
    Row::from(row.cells.map(|text| Cell::new(text).fg(color)))
}

fn color(kind: RowKind) -> Color {
    match kind {
        RowKind::NoPullRequests | RowKind::MergedPullRequest => Color::Green,
        RowKind::OpenPullRequest => {
            let (r, g, b) = ORANGE;
            Color::Rgb { r, g, b }
        }
        RowKind::Failed => Color::Red,
        RowKind::Loading => Color::DarkGrey,
        RowKind::ClosedPullRequest => Color::Grey,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::view::fixtures::report;
    use crate::domain::error::SourceError;

    /// An output that always fails with this kind of error.
    struct Failing(ErrorKind);

    impl Write for Failing {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(self.0.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn prints_the_table_and_a_line_break() {
        let mut out = Vec::new();
        print(&mut out, &[]).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("{}\n", render(&[]))
        );
    }

    #[test]
    fn a_reader_that_stops_early_is_not_an_error() {
        [
            (ErrorKind::BrokenPipe, Ok(())),
            (ErrorKind::StorageFull, Err(ErrorKind::StorageFull)),
        ]
        .into_iter()
        .for_each(|(kind, expected)| {
            let result = print(&mut Failing(kind), &[]).map_err(|error| error.kind());
            assert_eq!(result, expected, "{kind:?}");
        });
    }

    #[test]
    fn empty_reports_render_only_the_header() {
        let output = render(&[]).to_string();
        assert!(HEADER.iter().all(|title| output.contains(title)));
    }

    #[test]
    fn each_kind_has_its_color() {
        [
            (RowKind::NoPullRequests, Color::Green),
            (RowKind::MergedPullRequest, Color::Green),
            (RowKind::ClosedPullRequest, Color::Grey),
            (
                RowKind::OpenPullRequest,
                Color::Rgb {
                    r: 255,
                    g: 165,
                    b: 0,
                },
            ),
            (RowKind::Failed, Color::Red),
            (RowKind::Loading, Color::DarkGrey),
        ]
        .into_iter()
        .for_each(|(kind, expected)| assert_eq!(color(kind), expected, "{kind:?}"));
    }

    #[test]
    fn rows_are_rendered_with_their_text() {
        let output = render(&[report("a/b", Err(SourceError::NotFound))]).to_string();
        assert!(output.contains("error: repository not found"), "{output}");
    }
}
