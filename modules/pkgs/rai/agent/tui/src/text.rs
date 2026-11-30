use unicode_width::UnicodeWidthChar;

pub fn sanitize(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.peek() {
                Some('[') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {
                    chars.next();
                }
            },
            '\t' => out.push_str("    "),
            '\n' => out.push('\n'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut rows = vec![];
    for line in text.split('\n') {
        wrap_line(line, width, &mut rows);
    }
    rows
}

fn wrap_line(line: &str, width: usize, rows: &mut Vec<String>) {
    let chars: Vec<(char, usize)> = line
        .chars()
        .map(|c| (c, c.width().unwrap_or(0)))
        .collect();

    if chars.is_empty() {
        rows.push(String::new());
        return;
    }

    let mut start = 0;
    while start < chars.len() {
        let mut w = 0;
        let mut end = start;
        let mut last_space = None;
        while end < chars.len() && w + chars[end].1 <= width {
            if chars[end].0 == ' ' {
                last_space = Some(end);
            }
            w += chars[end].1;
            end += 1;
        }

        if end >= chars.len() {
            rows.push(chars[start..].iter().map(|(c, _)| c).collect());
            return;
        }

        let split = match last_space {
            Some(s) if s > start => s + 1,
            _ if end == start => start + 1,
            _ => end,
        };

        let row: String = chars[start..split].iter().map(|(c, _)| c).collect();
        rows.push(row.trim_end_matches(' ').to_string());
        start = split;
    }
}

pub fn width(s: &str) -> usize {
    s.chars().map(|c| c.width().unwrap_or(0)).sum()
}

pub fn truncate(s: &str, max: usize) -> String {
    if width(s) <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = c.width().unwrap_or(0);
        if w + cw + 1 > max {
            break;
        }
        out.push(c);
        w += cw;
    }
    out.push('…');
    out
}
