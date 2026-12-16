//! The downloadable report. The server sends Markdown and the page is built here, so that nothing
//! a server says can become markup in a file opened from this computer. The converter follows the
//! engine's (`fullreport::to_html`), which this portable crate cannot depend on.

/// Escapes text and turns the two inline marks `render` uses (code and bold) into tags.
fn inline(text: &str) -> String {
    let safe = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let mut out = String::new();
    // Odd pieces are inside backticks; bold is not applied there.
    for (i, piece) in safe.split('`').enumerate() {
        if i % 2 == 1 {
            out.push_str(&format!("<code>{piece}</code>"));
            continue;
        }
        for (j, part) in piece.split("**").enumerate() {
            if j % 2 == 1 {
                out.push_str(&format!("<strong>{part}</strong>"));
            } else {
                out.push_str(part);
            }
        }
    }
    out
}

/// Splits a table row on unescaped pipes.
pub(crate) fn cells(row: &str) -> Vec<String> {
    let row = row.trim().trim_start_matches('|');
    let row = row.strip_suffix('|').unwrap_or(row);
    row.replace("\\|", "\u{0}")
        .split('|')
        .map(|c| c.trim().replace('\u{0}', "|"))
        .collect()
}

fn close(html: &mut String, open: &mut &'static str, next: &'static str) {
    if *open != next {
        if !open.is_empty() {
            html.push_str(&format!("</{open}>\n"));
        }
        if !next.is_empty() {
            html.push_str(&format!("<{next}>\n"));
        }
        *open = next;
    }
}

/// A self-contained HTML page from the Markdown of `tw report --full`. All of it is escaped, and
/// the page forbids scripts and anything loaded from elsewhere.
pub fn to_html(markdown: &str) -> String {
    let mut html = String::from(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>Tunewright report</title>\n<style>\n\
         body{font:15px/1.5 system-ui,sans-serif;max-width:62rem;margin:2rem auto;padding:0 1rem}\n\
         table{border-collapse:collapse;display:block;overflow-x:auto}\n\
         th,td{border:1px solid #bbb;padding:.3rem .6rem;text-align:left;vertical-align:top}\n\
         code{background:#8882;padding:0 .2rem}\n\
         </style>\n</head>\n<body>\n",
    );
    let mut open = "";
    let mut header_row = false;
    for line in markdown.lines() {
        let text = line.trim_start();
        if text.starts_with('|') {
            if open != "table" {
                close(&mut html, &mut open, "table");
                header_row = true;
            }
            let row = cells(text);
            let rule = |c: &String| !c.is_empty() && c.chars().all(|ch| ch == '-' || ch == ':');
            if row.iter().all(rule) {
                continue;
            }
            // The server table has an empty header; leave it out.
            if !(header_row && row.iter().all(String::is_empty)) {
                let tag = if header_row { "th" } else { "td" };
                html.push_str("<tr>");
                for c in &row {
                    html.push_str(&format!("<{tag}>{}</{tag}>", inline(c)));
                }
                html.push_str("</tr>\n");
            }
            header_row = false;
        } else if let Some(item) = text.strip_prefix("- ") {
            close(&mut html, &mut open, "ul");
            html.push_str(&format!("<li>{}</li>\n", inline(item)));
        } else if let Some(quote) = text.strip_prefix("> ") {
            close(&mut html, &mut open, "blockquote");
            html.push_str(&format!("<p>{}</p>\n", inline(quote)));
        } else {
            close(&mut html, &mut open, "");
            let level = text.chars().take_while(|c| *c == '#').count();
            if (1..=6).contains(&level) && text[level..].starts_with(' ') {
                let title = inline(text[level..].trim());
                html.push_str(&format!("<h{level}>{title}</h{level}>\n"));
            } else if !text.is_empty() {
                html.push_str(&format!("<p>{}</p>\n", inline(text)));
            }
        }
    }
    close(&mut html, &mut open, "");
    html.push_str("</body>\n</html>\n");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_from_the_server_becomes_markup() {
        let page = to_html(
            "# T <img src=x onerror=a>\n\n| a |\n|---|\n| <script>1</script> |\n\n- `</code><script>`\n> <meta http-equiv=refresh content=0>\n<a href=//evil>x</a>\n",
        );
        for markup in ["<script", "<img", "<a ", "<meta http-equiv=refresh"] {
            assert!(!page.contains(markup), "{markup} in {page}");
        }
        assert!(page.contains("default-src 'none'; style-src 'unsafe-inline'"));
        assert!(page.contains("<td>&lt;script&gt;1&lt;/script&gt;</td>"));
    }
}
