use std::{borrow::Cow, fmt::Write};

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd, html};
use ratatui::style::Color;

pub fn escape(text: &str) -> Cow<'_, str> {
    if !text.contains(['&', '<', '>', '"']) {
        return Cow::Borrowed(text);
    }
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            _ => escaped.push(c),
        }
    }
    Cow::Owned(escaped)
}

pub fn code(out: &mut String, text: &str, lang: &str) {
    write!(
        out,
        "<section><header>{}<button type=button>Copy</button></header><pre><code>",
        escape(lang)
    )
    .unwrap();
    if lang.is_empty() {
        out.push_str(&escape(text));
    } else {
        for (i, line) in crate::markdown::highlight(text, lang)
            .into_iter()
            .enumerate()
        {
            if i != 0 {
                out.push('\n');
            }
            for span in line {
                let part = escape(&span.content);
                if let Some(Color::Rgb(r, g, b)) = span.style.fg {
                    write!(
                        out,
                        "<span style=\"color:#{r:02x}{g:02x}{b:02x}\">{part}</span>"
                    )
                    .unwrap();
                } else {
                    out.push_str(&part);
                }
            }
        }
    }
    out.push_str("</code></pre></section>");
}

pub fn markdown(out: &mut String, text: &str, hard_breaks: bool) {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut parser = Parser::new_ext(text, options);
    let events = std::iter::from_fn(|| {
        Some(match parser.next()? {
            Event::Html(s) | Event::InlineHtml(s) => Event::Text(s),
            Event::SoftBreak if hard_breaks => Event::HardBreak,
            Event::Start(Tag::Image { .. }) => Event::Start(Tag::Emphasis),
            Event::End(TagEnd::Image) => Event::End(TagEnd::Emphasis),
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                let allowed = dest_url.starts_with("https://") || dest_url.starts_with("http://");
                Event::Start(Tag::Link {
                    link_type,
                    dest_url: if allowed { dest_url } else { "#".into() },
                    title,
                    id,
                })
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match &kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or_default()
                    }
                    CodeBlockKind::Indented => "",
                };
                let mut source = String::new();
                for item in parser.by_ref() {
                    match item {
                        Event::Text(s) => source.push_str(&s),
                        Event::End(TagEnd::CodeBlock) => break,
                        _ => {}
                    }
                }
                let mut block = String::new();
                code(&mut block, &source, lang);
                Event::Html(block.into())
            }
            event => event,
        })
    });
    html::push_html(out, events);
}
