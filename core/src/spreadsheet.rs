//! What a CSV file needs so that a spreadsheet opens it as it was meant.

/// What Excel tells a file in UTF-8 by: it puts it at the start of its own "CSV UTF-8" files.
pub const BYTE_ORDER_MARK: &[u8] = b"\xEF\xBB\xBF";

/// The signs a formula starts with, and their wide forms, which some spreadsheets take for them.
const SIGNS: [char; 8] = [
    '=', '+', '-', '@', '\u{FF1D}', '\u{FF0B}', '\u{FF0D}', '\u{FF20}',
];

/// `text`, which comes from outside, as the cell that holds it: with an apostrophe before each sign that
/// would start a formula, so that it stays a text. That is at the start of the text and after whatever a
/// spreadsheet may split cells on: which one it goes by is its own setting, not the file's, and quotes
/// inside a cell do not keep it from splitting there. Blanks and quotes before the sign change nothing.
pub fn as_text(text: &str) -> String {
    let mut written = String::with_capacity(text.len());
    let mut a_cell_may_start = true;
    for c in text.chars() {
        if a_cell_may_start && SIGNS.contains(&c) {
            written.push('\'');
        }
        written.push(c);
        a_cell_may_start = splits(c) || (a_cell_may_start && (is_blank(c) || c == '"'));
    }
    written
}

/// Whether a spreadsheet may take `c` for the end of a cell: tabs and line ends are control characters.
fn splits(c: char) -> bool {
    c.is_control() || matches!(c, ',' | ';' | '|' | '\u{2028}' | '\u{2029}')
}

/// Whether `c` is white space, or not seen at all.
fn is_blank(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_that_would_start_a_formula_has_an_apostrophe_before_it() {
        for (text, written) in [
            ("=1+1", "'=1+1"),
            ("+1", "'+1"),
            ("-1", "'-1"),
            ("@SUM(A1)", "'@SUM(A1)"),
            (" =1", " '=1"),
            ("\t=1", "\t'=1"),
            ("\r\n+1", "\r\n'+1"),
            ("\u{A0}+1", "\u{A0}'+1"),
            ("\u{FEFF}=1", "\u{FEFF}'=1"),
            ("\u{200B}=1", "\u{200B}'=1"),
            ("\u{FF1D}1", "'\u{FF1D}1"),
            ("\"=1", "\"'=1"),
            ("Door, =1", "Door, '=1"),
            ("Door;-1", "Door;'-1"),
            ("Door\t+1", "Door\t'+1"),
            ("Door|@1", "Door|'@1"),
            ("Door\n\"\" =1,=2", "Door\n\"\" '=1,'=2"),
        ] {
            assert_eq!(as_text(text), written);
        }
        // Elsewhere a sign starts no cell.
        for text in [
            "",
            "Printer",
            "a=1",
            "5 - 3 = 2",
            "Door, the 2-3",
            "x\"=1",
            "'=1",
            ",'=1",
        ] {
            assert_eq!(as_text(text), text);
        }
    }
}
