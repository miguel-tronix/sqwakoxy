//! Aligned table pages for delimited files (CSV) and spreadsheets.
//!
//! The canvas draws any block whose lines carry `│`/`─` in a monospace font,
//! so a table is rendered as box-drawing rows with one width per column. The
//! header repeats on every page and a row never straddles a page break, which
//! keeps the page a reader sees and the text `_doc/get_text` returns in step.

use crate::OutlineItem;

/// Data rows on a page. The canvas shows roughly forty monospace lines, and a
/// page also carries its header, its rule and, when the table spans several
/// pages, a row-range note.
const ROWS_PER_PAGE: usize = 34;
/// Widest table the monospace canvas shows without clipping: at the default
/// page width a monospace line holds about 77 characters.
const MAX_TABLE_WIDTH: usize = 76;
const MIN_COL_WIDTH: usize = 3;
const MAX_COL_WIDTH: usize = 32;
/// Paginated spreadsheet/CSV tables render in a horizontally scrollable grid,
/// so individual columns can keep up to this many characters without squashing.
const MAX_PAGE_COL_WIDTH: usize = 120;

/// One worksheet laid out as a table under a `# <name>` heading.
pub(crate) struct Sheet {
    pub name: String,
    /// First row of the sheet, repeated as the header on every page.
    pub header: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// 1-based source row number of `rows[0]`.
    pub first_row: u32,
    /// 1-based source row number of the last row of the sheet.
    pub last_row: u32,
}

/// Split a delimited document into rows of cells (RFC 4180 quoting: `""` for a
/// literal quote, quoted fields may carry the delimiter and line breaks).
pub(crate) fn parse_delimited(body: &str, delimiter: char) -> Vec<Vec<String>> {
    let normalised = body.replace("\r\n", "\n").replace('\r', "\n");
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = normalised.chars();

    while let Some(ch) = chars.next() {
        if quoted {
            match ch {
                '"' => {
                    if chars.clone().next() == Some('"') {
                        chars.next();
                        field.push('"');
                    } else {
                        quoted = false;
                    }
                }
                other => field.push(other),
            }
            continue;
        }
        match ch {
            '"' if field.is_empty() => quoted = true,
            '"' => field.push('"'),
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            other if other == delimiter => row.push(std::mem::take(&mut field)),
            other => field.push(other),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }

    // A trailing newline leaves a row with nothing in it; drop empty rows.
    rows.retain(|row| row.iter().any(|cell| !cell.trim().is_empty()));
    rows
}

/// The delimiter a document reads as: whichever occurs most often on its first
/// few lines, with `,` winning ties so ordinary CSV keeps its own format.
pub(crate) fn detect_delimiter(body: &str) -> char {
    let sample = body.lines().take(20).collect::<Vec<_>>().join("\n");
    let mut best = ',';
    let mut best_count = 0_usize;
    for candidate in [',', '\t', ';', '|'] {
        let count = sample.matches(candidate).count();
        if count > best_count {
            best = candidate;
            best_count = count;
        }
    }
    best
}

/// Paginate a delimited file: its first row is the header of one table.
pub(crate) fn paginate_delimited(body: &str) -> (Vec<String>, Vec<OutlineItem>) {
    let rows = parse_delimited(body, detect_delimiter(body));
    let Some((header, data)) = rows.split_first() else {
        return (vec![String::new()], Vec::new());
    };
    // Row numbers count the header itself as source row 1.
    let pages = paginate(header, data, None, 2, rows.len() as u32);
    (pages, Vec::new())
}

/// Paginate workbook sheets, each a table under a `# <sheet>` heading.
pub(crate) fn paginate_sheets(sheets: &[Sheet]) -> (Vec<String>, Vec<OutlineItem>) {
    let mut pages = Vec::new();
    let mut outline = Vec::new();
    for sheet in sheets {
        outline.push(OutlineItem {
            title: sheet.name.clone(),
            page: pages.len() as u32 + 1,
            level: 1,
        });
        pages.extend(paginate(
            &sheet.header,
            &sheet.rows,
            Some(&sheet.name),
            sheet.first_row,
            sheet.last_row,
        ));
    }
    if pages.is_empty() {
        pages.push(String::new());
    }
    (pages, outline)
}

/// Render `header` and `rows` as one aligned block — for tables that live
/// inside another document, such as a Word table on the fallback text path.
pub(crate) fn render_table(header: &[String], rows: &[Vec<String>]) -> String {
    let widths = column_widths(header, rows, MAX_COL_WIDTH, Some(MAX_TABLE_WIDTH));
    let numeric = numeric_columns(rows, &widths);
    let mut out = render_row(header, &widths, &numeric);
    out.push('\n');
    out.push_str(&rule_line(&widths));
    for row in rows {
        out.push('\n');
        out.push_str(&render_row(row, &widths, &numeric));
    }
    out
}

/// Lay `data` out in pages of [`ROWS_PER_PAGE`] rows, each starting with the
/// repeated header and rule. `heading` is prepended to the first page as a
/// `# heading` line; `first_row`/`last_row` are the source row numbers the
/// data spans, quoted in the note when there is more than one page.
fn paginate(
    header: &[String],
    data: &[Vec<String>],
    heading: Option<&str>,
    first_row: u32,
    last_row: u32,
) -> Vec<String> {
    let widths = column_widths(header, data, MAX_PAGE_COL_WIDTH, None);
    let numeric = numeric_columns(data, &widths);
    let rule = rule_line(&widths);
    let chunks: Vec<&[Vec<String>]> = if data.is_empty() {
        vec![&[]]
    } else {
        data.chunks(ROWS_PER_PAGE).collect()
    };
    let several_pages = chunks.len() > 1;

    let mut pages = Vec::with_capacity(chunks.len());
    for (index, chunk) in chunks.iter().enumerate() {
        let mut page = String::new();
        if index == 0
            && let Some(name) = heading
        {
            page.push_str("# ");
            page.push_str(name);
            page.push_str("\n\n");
        }
        if several_pages {
            let start = first_row + (index * ROWS_PER_PAGE) as u32;
            let end = start + chunk.len().saturating_sub(1) as u32;
            page.push_str(&format!("Rows {start}-{end} of {last_row}\n\n"));
        }
        page.push_str(&render_row(header, &widths, &numeric));
        page.push('\n');
        page.push_str(&rule);
        for row in *chunk {
            page.push('\n');
            page.push_str(&render_row(row, &widths, &numeric));
        }
        pages.push(page);
    }
    pages
}

/// Column widths: the widest cell of each column, capped at `max_col_width`,
/// then optionally shrunk one character at a time until the row fits
/// `max_table_width`.
fn column_widths(
    header: &[String],
    data: &[Vec<String>],
    max_col_width: usize,
    max_table_width: Option<usize>,
) -> Vec<usize> {
    let cols = header
        .len()
        .max(data.iter().map(Vec::len).max().unwrap_or(0))
        .max(1);
    let mut widths = vec![1_usize; cols];
    let fit = |row: &[String], widths: &mut Vec<usize>| {
        for (index, cell) in row.iter().enumerate().take(cols) {
            let width = cell.chars().count().min(max_col_width);
            widths[index] = widths[index].max(width);
        }
    };
    fit(header, &mut widths);
    for row in data {
        fit(row, &mut widths);
    }

    if let Some(max_table_width) = max_table_width {
        loop {
            let total = widths.iter().sum::<usize>() + widths.len() * 3 + 1;
            if total <= max_table_width {
                break;
            }
            let Some(widest) = widths
                .iter()
                .enumerate()
                .filter(|(_, width)| **width > MIN_COL_WIDTH)
                .max_by_key(|(_, width)| **width)
                .map(|(index, _)| index)
            else {
                break;
            };
            widths[widest] -= 1;
        }
    }
    widths
}

/// Columns whose non-empty cells all read as numbers, so their values can be
/// right-aligned the way a spreadsheet shows them. The header is a label and
/// is deliberately not part of the test.
fn numeric_columns(data: &[Vec<String>], widths: &[usize]) -> Vec<bool> {
    (0..widths.len())
        .map(|index| {
            let mut seen = false;
            for row in data {
                let Some(cell) = row.get(index) else {
                    continue;
                };
                let cell = cell.trim();
                if cell.is_empty() {
                    continue;
                }
                if !is_number(cell) {
                    return false;
                }
                seen = true;
            }
            seen
        })
        .collect()
}

fn is_number(cell: &str) -> bool {
    let cleaned = cell
        .trim()
        .trim_start_matches(&['+', '-', '$', '£', '€'][..])
        .trim_end_matches('%')
        .replace(',', "");
    !cleaned.is_empty() && cleaned.parse::<f64>().is_ok()
}

/// `│ cell │ cell │`, padded to the column widths. Values wider than their
/// column are cut with an ellipsis so the row keeps its shape.
fn render_row(row: &[String], widths: &[usize], numeric: &[bool]) -> String {
    let mut out = String::from("│");
    for (index, width) in widths.iter().enumerate() {
        let raw = row.get(index).map_or("", String::as_str);
        let single = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut cell = single;
        let mut truncated = false;
        if cell.chars().count() > *width {
            cell = cell.chars().take(width.saturating_sub(1)).collect();
            cell.push('…');
            truncated = true;
        }
        let pad = width.saturating_sub(cell.chars().count());
        out.push(' ');
        if numeric.get(index).copied().unwrap_or(false) && !truncated {
            out.extend(std::iter::repeat_n(' ', pad));
            out.push_str(&cell);
        } else {
            out.push_str(&cell);
            out.extend(std::iter::repeat_n(' ', pad));
        }
        out.push_str(" │");
    }
    out
}

/// `├───┼───┤`, one segment per column, so it lines up with [`render_row`].
fn rule_line(widths: &[usize]) -> String {
    let mut out = String::from("├");
    for (index, width) in widths.iter().enumerate() {
        if index > 0 {
            out.push('┼');
        }
        out.extend(std::iter::repeat_n('─', width + 2));
    }
    out.push('┤');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quoted_fields() {
        let body = "name,note\n\"Smith, Jane\",\"said \"\"hi\"\"\nand left\"\n\n";
        let rows = parse_delimited(body, ',');
        assert_eq!(
            rows,
            vec![
                vec!["name".to_string(), "note".to_string()],
                vec![
                    "Smith, Jane".to_string(),
                    "said \"hi\"\nand left".to_string()
                ],
            ]
        );
    }

    #[test]
    fn picks_the_delimiter_the_file_is_built_from() {
        assert_eq!(detect_delimiter("a,b,c\n1,2,3\n"), ',');
        assert_eq!(detect_delimiter("a\tb\n1\t2\n"), '\t');
        assert_eq!(detect_delimiter("single column\nvalue\n"), ',');
    }

    #[test]
    fn pages_carry_a_repeated_header_and_whole_rows() {
        let mut body = String::from("id,amount,description\n");
        for index in 1..=80 {
            body.push_str(&format!("{index},{index}.50,row {index}\n"));
        }
        let (pages, outline) = paginate_delimited(&body);
        assert!(outline.is_empty());
        assert_eq!(pages.len(), 3);
        assert!(pages[0].contains("Rows 2-35 of 81"));
        assert!(pages[1].contains("Rows 36-69 of 81"));
        assert!(pages[2].contains("Rows 70-81 of 81"));

        for page in &pages {
            assert!(page.contains("│ id"), "header must repeat: {page}");
            assert!(page.contains("├"));
        }
        // Rows stay whole and in order across the break: page one carries ids
        // 1..34, page two starts at 35.
        assert!(pages[0].contains("│ 34 "));
        assert!(pages[1].contains("│ 35 "));
        assert!(!pages[0].contains("│ 35 "));
    }

    #[test]
    fn numbers_align_to_the_right_and_wide_cells_are_cut() {
        let header = vec!["amount".to_string(), "note".to_string()];
        let rows = vec![
            vec!["1".to_string(), "short".to_string()],
            vec![
                "1234.5".to_string(),
                "a very long note that will not fit".to_string(),
            ],
        ];
        let block = render_table(&header, &rows);
        let lines: Vec<&str> = block.lines().collect();
        assert!(lines[2].contains("│      1 │"), "right-aligned: {block}");
        assert!(lines[3].contains("│ 1234.5 │"), "right-aligned: {block}");
        assert!(lines[3].contains("…"), "wide cells are cut: {block}");
        assert_eq!(lines[1].chars().filter(|c| *c == '┼').count(), 1);
    }

    #[test]
    fn sheets_start_with_a_heading_and_keep_their_own_rows() {
        let sheet = Sheet {
            name: "Sales".to_string(),
            header: vec!["region".to_string(), "total".to_string()],
            rows: (1..=40)
                .map(|index| vec![format!("region {index}"), format!("{index}.00")])
                .collect(),
            first_row: 2,
            last_row: 41,
        };
        let (pages, outline) = paginate_sheets(&[sheet]);
        assert_eq!(outline.len(), 1);
        assert_eq!(outline[0].title, "Sales");
        assert_eq!(outline[0].page, 1);
        assert!(pages[0].starts_with("# Sales\n"));
        assert!(pages[1].contains("Rows 36-41 of 41"));
        assert!(!pages[1].contains("# Sales"));
    }
}
