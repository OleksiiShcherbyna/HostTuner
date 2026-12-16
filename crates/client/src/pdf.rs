//! The report as a PDF, written here without extra libraries: A4, the built-in Helvetica fonts,
//! headings, paragraphs, lists and tables. Only the Western (WinAnsi) characters those fonts
//! hold can be printed; the report is English, and anything else becomes `?`.
use crate::report::cells;

const PAGE: (f32, f32) = (595.0, 842.0);
const MARGIN: f32 = 42.0;
const WIDTH: f32 = PAGE.0 - 2.0 * MARGIN;
const GAP: f32 = 6.0;

/// Rough Helvetica advance in units of the font size; on the generous side, so lines fit.
fn advance(c: char) -> f32 {
    match c {
        'i' | 'j' | 'l' | '\'' | '|' => 0.24,
        ' ' | '.' | ',' | ':' | ';' | '!' | 'f' | 't' | 'I' | '/' | '[' | ']' => 0.30,
        'r' | '(' | ')' | '-' | '"' => 0.36,
        'm' | 'M' | 'W' | '@' | '%' => 0.92,
        'w' | 'O' | 'Q' | 'G' => 0.79,
        c if c.is_uppercase() => 0.70,
        _ => 0.57,
    }
}

fn measure(text: &str, size: f32) -> f32 {
    text.chars().map(advance).sum::<f32>() * size
}

/// Breaks at spaces; a word wider than the column is broken where it must be.
fn wrap(text: &str, size: f32, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let joined = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if measure(&joined, size) <= width {
            line = joined;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        for c in word.chars() {
            line.push(c);
            if measure(&line, size) > width && line.chars().count() > 1 {
                line.pop();
                lines.push(std::mem::take(&mut line));
                line.push(c);
            }
        }
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

/// The inline marks of Markdown are not drawn, so they are taken out.
fn plain(text: &str) -> String {
    text.replace("**", "").replace('`', "")
}

/// A PDF string: WinAnsi bytes with the three special characters escaped.
fn literal(text: &str) -> Vec<u8> {
    let mut out = vec![b'('];
    for c in text.chars() {
        let byte = match c {
            '(' | ')' | '\\' => {
                out.push(b'\\');
                c as u8
            }
            ' '..='~' | '\u{a0}'..='\u{ff}' => c as u32 as u8,
            '—' => 0x97,
            '–' => 0x96,
            '‘' => 0x91,
            '’' => 0x92,
            '“' => 0x93,
            '”' => 0x94,
            '•' => 0x95,
            '…' => 0x85,
            '€' => 0x80,
            _ => b'?',
        };
        out.push(byte);
    }
    out.push(b')');
    out
}

struct Pages {
    done: Vec<Vec<u8>>,
    page: Vec<u8>,
    y: f32,
}

impl Pages {
    fn room(&mut self, height: f32) {
        if self.y - height < MARGIN && !self.page.is_empty() {
            self.done.push(std::mem::take(&mut self.page));
            self.y = PAGE.1 - MARGIN;
        }
    }

    fn text(&mut self, x: f32, y: f32, size: f32, bold: bool, text: &str) {
        let font = if bold { "F2" } else { "F1" };
        self.page
            .extend(format!("BT /{font} {size} Tf {x:.1} {y:.1} Td ").bytes());
        self.page.extend(literal(text));
        self.page.extend_from_slice(b" Tj ET\n");
    }

    fn paragraph(&mut self, indent: f32, size: f32, bold: bool, text: &str) {
        for line in wrap(text, size, WIDTH - indent) {
            let height = size * 1.35;
            self.room(height);
            self.y -= height;
            self.text(MARGIN + indent, self.y, size, bold, &line);
        }
    }

    /// Columns share the width by the length of their longest cell, within limits.
    fn table(&mut self, rows: &[Vec<String>]) {
        const SIZE: f32 = 8.5;
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return;
        }
        let longest = |i: usize, of: &dyn Fn(&str) -> f32| {
            rows.iter()
                .filter_map(|r| r.get(i))
                .map(|c| of(c))
                .fold(0.0, f32::max)
        };
        // No word is broken if it can be helped; what is left goes by the length of the text.
        let least: Vec<f32> = (0..columns)
            .map(|i| {
                longest(i, &|c| {
                    c.split_whitespace()
                        .map(|w| measure(w, SIZE))
                        .fold(0.0, f32::max)
                })
                .min(WIDTH / columns as f32)
                    + GAP
            })
            .collect();
        let weight: Vec<f32> = (0..columns)
            .map(|i| longest(i, &|c| c.chars().count() as f32).clamp(1.0, 60.0))
            .collect();
        let total: f32 = weight.iter().sum();
        let spare = (WIDTH - least.iter().sum::<f32>()).max(0.0);
        let widths: Vec<f32> = least
            .iter()
            .zip(&weight)
            .map(|(l, w)| l + spare * w / total)
            .collect();
        for (n, row) in rows.iter().enumerate() {
            // The server table has an empty header: nothing to draw, and no line is bold.
            if row.iter().all(String::is_empty) {
                continue;
            }
            let cells: Vec<Vec<String>> = row
                .iter()
                .zip(&widths)
                .map(|(c, w)| wrap(c, SIZE, w - GAP))
                .collect();
            let lines = cells.iter().map(Vec::len).max().unwrap_or(1);
            let step = SIZE * 1.3;
            self.room(step * lines.min(40) as f32 + 4.0);
            for line in 0..lines {
                self.room(step);
                self.y -= step;
                let mut x = MARGIN;
                for (cell, w) in cells.iter().zip(&widths) {
                    if let Some(t) = cell.get(line) {
                        self.text(x, self.y, SIZE, n == 0, t);
                    }
                    x += w;
                }
            }
            self.y -= 4.0;
            self.page.extend(
                format!(
                    "0.8 G 0.5 w {MARGIN} {y:.1} m {end:.1} {y:.1} l S\n",
                    y = self.y,
                    end = MARGIN + WIDTH
                )
                .bytes(),
            );
        }
        self.y -= 4.0;
    }
}

fn layout(markdown: &str) -> Vec<Vec<u8>> {
    let mut pages = Pages {
        done: Vec::new(),
        page: Vec::new(),
        y: PAGE.1 - MARGIN,
    };
    let mut table: Vec<Vec<String>> = Vec::new();
    for line in markdown.lines().chain([""]) {
        let text = line.trim_start();
        if text.starts_with('|') {
            let row: Vec<String> = cells(text).iter().map(|c| plain(c)).collect();
            let rule = |c: &String| !c.is_empty() && c.chars().all(|ch| ch == '-' || ch == ':');
            if !row.iter().all(rule) {
                table.push(row);
            }
            continue;
        }
        pages.table(&table);
        table.clear();
        let level = text.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&level) && text[level..].starts_with(' ') {
            let size = [18.0, 13.0, 11.5][level.min(3) - 1];
            pages.y -= 8.0;
            // A heading does not stay alone at the foot of a page.
            pages.room(size * 1.35 + 40.0);
            pages.paragraph(0.0, size, true, &plain(text[level..].trim()));
            pages.y -= 3.0;
        } else if let Some(item) = text.strip_prefix("- ") {
            let indent = (line.len() - text.len()) as f32 * 6.0 + 10.0;
            pages.paragraph(indent, 9.5, false, &format!("• {}", plain(item)));
        } else if !text.is_empty() {
            let quoted = text.strip_prefix("> ");
            let indent = if quoted.is_some() { 14.0 } else { 0.0 };
            pages.paragraph(indent, 9.5, false, &plain(quoted.unwrap_or(text)));
            pages.y -= 3.0;
        }
    }
    pages.done.push(pages.page);
    pages.done
}

pub fn from_markdown(markdown: &str) -> Vec<u8> {
    let pages = layout(markdown);
    // Objects: 1 catalogue, 2 page tree, 3 and 4 fonts, then a page and its content each.
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", 5 + 2 * i))
        .collect();
    let font = |name: &str| {
        format!("<< /Type /Font /Subtype /Type1 /BaseFont /{name} /Encoding /WinAnsiEncoding >>")
            .into_bytes()
    };
    let mut objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        )
        .into_bytes(),
        font("Helvetica"),
        font("Helvetica-Bold"),
    ];
    for (i, content) in pages.into_iter().enumerate() {
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Contents {} 0 R \
                 /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> >>",
                PAGE.0,
                PAGE.1,
                6 + 2 * i
            )
            .into_bytes(),
        );
        let mut stream = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        stream.extend(content);
        stream.extend_from_slice(b"endstream");
        objects.push(stream);
    }
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).bytes());
        out.extend(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let start = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for offset in offsets {
        out.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n",
            objects.len() + 1
        )
        .bytes(),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_report_has_pages_and_server_text_cannot_leave_its_string() {
        let mut md =
            String::from("# T\n\n| | |\n|---|---|\n| CPU | a) Tj ET (b \\ |\n\n- x — y Ж\n");
        md.push_str(&"A line of the report.\n\n".repeat(200));
        let pdf = from_markdown(&md);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.starts_with("%PDF-1.4") && text.ends_with("%%EOF\n"));
        let count = layout(&md).len();
        assert!(count > 2 && text.contains(&format!("/Count {count} ")));
        assert!(text.contains("(a\\) Tj ET \\(b \\\\)"));
        assert!(wrap(&"x".repeat(500), 10.0, 100.0).len() > 10);
        assert_eq!(literal("Ж"), b"(?)");
    }
}
