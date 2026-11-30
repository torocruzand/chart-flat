//! A tiny Rust tokenizer for the code panels' syntax colors.

use chart_flat::svg_flat::Color;

/// What a token is, for coloring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `let`, `fn`, `if`, …
    Keyword,
    /// A string literal.
    String,
    /// A number literal.
    Number,
    /// An identifier followed by `(` after a `.` or `::`.
    Method,
    /// A capitalized identifier.
    Type,
    /// A `//` comment to the end of the line.
    Comment,
    /// Anything else, including whitespace and newlines.
    Plain,
}

impl Kind {
    /// The token color shared by every backend's code panel (on the dark
    /// panel background).
    pub const fn color(self) -> Color {
        match self {
            Kind::Keyword => Color::rgb(0xc6, 0x78, 0xdd),
            Kind::String => Color::rgb(0xe5, 0xc0, 0x7b),
            Kind::Number => Color::rgb(0xf2, 0x9a, 0x6b),
            Kind::Method => Color::rgb(0x61, 0xaf, 0xef),
            Kind::Type => Color::rgb(0x56, 0xb6, 0xc2),
            Kind::Comment => Color::rgb(0x7f, 0x84, 0x8e),
            Kind::Plain => Color::rgb(0xdc, 0xdf, 0xe4),
        }
    }
}

/// One token of a snippet.
#[derive(Clone, Copy, Debug)]
pub struct Token<'a> {
    /// The source text.
    pub text: &'a str,
    /// Its kind.
    pub kind: Kind,
}

const KEYWORDS: &[&str] = &[
    "let", "mut", "fn", "if", "else", "match", "for", "in", "while", "loop", "return", "use", "pub", "struct", "impl",
    "true", "false", "Some", "None", "Ok", "Err", "move", "as",
];

/// Splits `code` into colored tokens; concatenated they are `code`.
pub fn tokens(code: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let bytes = code.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let c = bytes[i];
        let kind = if code[i..].starts_with("//") {
            i = code[i..].find('\n').map_or(bytes.len(), |n| i + n);
            Kind::Comment
        } else if c == b'"' {
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                i += if bytes[i] == b'\\' { 2 } else { 1 };
            }
            i = (i + 1).min(bytes.len());
            Kind::String
        } else if c.is_ascii_digit() {
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_') {
                i += 1;
            }
            Kind::Number
        } else if c.is_ascii_alphabetic() || c == b'_' {
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &code[start..i];
            if KEYWORDS.contains(&word) {
                Kind::Keyword
            } else if bytes.get(i) == Some(&b'(') || bytes.get(i) == Some(&b'!') {
                Kind::Method
            } else if c.is_ascii_uppercase() {
                Kind::Type
            } else {
                Kind::Plain
            }
        } else {
            // One character (a whole UTF-8 sequence) of punctuation or space.
            i += code[i..].chars().next().map_or(1, char::len_utf8);
            Kind::Plain
        };
        out.push(Token {
            text: &code[start..i],
            kind,
        });
    }
    out
}
