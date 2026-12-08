#[derive(Debug, Clone)]
pub(super) struct Token {
    pub(super) column: usize,
    pub(super) end_column: usize,
    pub(super) end_line: usize,
    pub(super) end_offset: usize,
    pub(super) line: usize,
    pub(super) offset: usize,
    pub(super) text: String,
}

#[derive(Debug, Clone)]
pub(super) struct LexError {
    pub(super) column: usize,
    pub(super) line: usize,
    pub(super) text: &'static str,
}

impl LexError {
    pub(super) fn message(&self) -> String {
        format!("{} at {}:{}", self.text, self.line, self.column)
    }
}

pub(super) fn lex_java(source: &str) -> (Vec<Token>, Vec<LexError>) {
    let mut tokens = Vec::new();
    let mut errors = Vec::new();
    let bytes = source.as_bytes();
    let mut offset = 0usize;
    let mut line = 1usize;
    let mut column = 1usize;

    while offset < source.len() {
        let ch = source[offset..].chars().next().expect("valid utf-8");
        let size = ch.len_utf8();

        if ch == '\r' {
            offset += size;
            if bytes.get(offset) == Some(&b'\n') {
                offset += 1;
            }
            line += 1;
            column = 1;
            continue;
        }
        if ch == '\n' {
            offset += size;
            line += 1;
            column = 1;
            continue;
        }
        if ch.is_whitespace() {
            offset += size;
            column += 1;
            continue;
        }
        if source[offset..].starts_with("//") {
            while offset < source.len() {
                let next = bytes[offset];
                if next == b'\n' || next == b'\r' {
                    break;
                }
                let c = source[offset..].chars().next().expect("utf-8");
                offset += c.len_utf8();
                column += 1;
            }
            continue;
        }
        if source[offset..].starts_with("/*") {
            let start_line = line;
            let start_column = column;
            offset += 2;
            column += 2;
            let mut closed = false;
            while offset < source.len() {
                if source[offset..].starts_with("*/") {
                    offset += 2;
                    column += 2;
                    closed = true;
                    break;
                }
                (offset, line, column) = advance_char(source, offset, line, column);
            }
            if !closed {
                errors.push(LexError {
                    column: start_column,
                    line: start_line,
                    text: "unterminated block comment",
                });
            }
            continue;
        }

        let start_offset = offset;
        let start_line = line;
        let start_column = column;

        if is_identifier_start(ch) {
            offset += size;
            column += 1;
            while offset < source.len() {
                let next = source[offset..].chars().next().expect("utf-8");
                if !is_identifier_part(next) {
                    break;
                }
                offset += next.len_utf8();
                column += 1;
            }
            tokens.push(make_token(
                source,
                start_offset,
                start_line,
                start_column,
                offset,
                line,
                column,
            ));
            continue;
        }

        if ch.is_ascii_digit() || ch.is_numeric() {
            offset += size;
            column += 1;
            while offset < source.len() {
                let next = source[offset..].chars().next().expect("utf-8");
                if !(is_identifier_part(next) || next == '.') {
                    break;
                }
                offset += next.len_utf8();
                column += 1;
            }
            tokens.push(make_token(
                source,
                start_offset,
                start_line,
                start_column,
                offset,
                line,
                column,
            ));
            continue;
        }

        if ch == '"' || ch == '\'' {
            let text_block = ch == '"' && source[offset..].starts_with("\"\"\"");
            let width = if text_block { 3 } else { size };
            offset += width;
            column += width;
            let mut closed = false;
            let mut escaped = false;
            while offset < source.len() {
                if text_block && source[offset..].starts_with("\"\"\"") {
                    offset += 3;
                    column += 3;
                    closed = true;
                    break;
                }
                let next = source[offset..].chars().next().expect("utf-8");
                if !text_block && !escaped && next == ch {
                    offset += next.len_utf8();
                    column += 1;
                    closed = true;
                    break;
                }
                if !text_block && (next == '\n' || next == '\r') {
                    break;
                }
                escaped = !text_block && next == '\\' && !escaped;
                (offset, line, column) = advance_char(source, offset, line, column);
            }
            if !closed {
                errors.push(LexError {
                    column: start_column,
                    line: start_line,
                    text: "unterminated literal",
                });
            }
            tokens.push(make_token(
                source,
                start_offset,
                start_line,
                start_column,
                offset,
                line,
                column,
            ));
            continue;
        }

        if source[offset..].starts_with("...") {
            offset += 3;
            column += 3;
        } else {
            offset += size;
            column += 1;
        }
        tokens.push(make_token(
            source,
            start_offset,
            start_line,
            start_column,
            offset,
            line,
            column,
        ));
    }

    (tokens, errors)
}

fn make_token(
    source: &str,
    start_offset: usize,
    start_line: usize,
    start_column: usize,
    end_offset: usize,
    end_line: usize,
    end_column: usize,
) -> Token {
    Token {
        column: start_column,
        end_column,
        end_line,
        end_offset,
        line: start_line,
        offset: start_offset,
        text: source[start_offset..end_offset].to_owned(),
    }
}

fn advance_char(
    source: &str,
    mut offset: usize,
    line: usize,
    column: usize,
) -> (usize, usize, usize) {
    let ch = source[offset..].chars().next().expect("utf-8");
    let width = ch.len_utf8();
    if ch == '\r' {
        offset += width;
        if source.as_bytes().get(offset) == Some(&b'\n') {
            offset += 1;
        }
        return (offset, line + 1, 1);
    }
    if ch == '\n' {
        return (offset + width, line + 1, 1);
    }
    (offset + width, line, column + 1)
}

pub(super) fn is_identifier_start(ch: char) -> bool {
    ch == '_' || ch == '$' || ch.is_alphabetic()
}

pub(super) fn is_identifier_part(ch: char) -> bool {
    is_identifier_start(ch) || ch.is_numeric()
}
