use std::{fmt::Write, io};

use rai_protocol::{
    Body, Content, Node, StopReason, ToolCall, ToolImage, ToolResult, TurnPayload, UserPayload,
};
use time::OffsetDateTime;

use super::markdown::{code, escape, markdown};
use crate::conversation::duration;

pub fn document<'a>(
    file: &mut impl io::Write,
    nodes: impl Iterator<Item = &'a Node>,
) -> io::Result<()> {
    write!(
        file,
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; script-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>Rai conversation</title><style>{}</style></head>
<body><main><h1>Rai <span>Conversation</span></h1>"#,
        include_str!("style.css")
    )?;
    let mut out = String::new();
    for node in nodes {
        out.clear();
        if node.is_reset() {
            out.push_str("<div class=reset>Context reset</div>");
        }
        let (class, role) = match &node.body {
            Body::User(_) => ("user", "You"),
            Body::Turn(_) => ("assistant", "Rai"),
        };
        write!(
            out,
            "<article class={class}><header><strong>{role}</strong>"
        )
        .unwrap();
        if let Some(turn) = node.turn() {
            write!(out, "<span>{}</span>", escape(&turn.message.model)).unwrap();
        }
        if let Ok(t) = OffsetDateTime::from_unix_timestamp(node.created_at.div_euclid(1000)) {
            write!(
                out,
                "<time>{} {:02}:{:02}:{:02} UTC</time>",
                t.date(),
                t.hour(),
                t.minute(),
                t.second()
            )
            .unwrap();
        }
        out.push_str("</header>");
        match &node.body {
            Body::User(u) => user(&mut out, u),
            Body::Turn(t) => assistant(&mut out, t),
        }
        if node.stop_reason == Some(StopReason::Length) {
            out.push_str("<p class=error>Response truncated</p>");
        }
        out.push_str("</article>");
        file.write_all(out.as_bytes())?;
    }
    write!(
        file,
        "</main><script>{}</script></body></html>",
        include_str!("script.js")
    )
}

fn image(out: &mut String, img: &ToolImage) {
    if matches!(
        img.mime_type.as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/bmp"
    ) {
        write!(
            out,
            r#"<img loading="lazy" alt="Attachment" src="data:{};base64,{}">"#,
            img.mime_type,
            escape(&img.data)
        )
        .unwrap();
    }
}

fn user(out: &mut String, user: &UserPayload) {
    if let Some(bash) = &user.bash {
        code(out, &bash.command, "bash");
        if bash.exclude {
            out.push_str("<small>Excluded from context</small>");
        }
        if let Some(r) = &bash.result {
            code(out, &r.output, "");
            out.push_str("<footer>");
            if let Some(status) = r.exit_code {
                write!(out, "Exit {status} ").unwrap();
            }
            if let Some(ms) = r.duration_ms {
                out.push_str(&duration(ms));
            }
            if r.cancelled {
                out.push_str(" · Cancelled");
            }
            if r.truncated {
                out.push_str(" · Truncated");
            }
            if let Some(error) = &r.error {
                write!(out, " <span class=error>{}</span>", escape(error)).unwrap();
            }
            out.push_str("</footer>");
        }
        return;
    }
    let mut start = 0;
    for (i, attachment) in user.images.iter().enumerate() {
        if let Some((before, next)) = attachment.split(&user.text, start, i) {
            markdown(out, before, true);
            start = next;
        }
        image(out, &attachment.image);
    }
    markdown(out, &user.text[start..], true);
}

fn assistant(out: &mut String, turn: &TurnPayload) {
    for content in &turn.message.content {
        match content {
            Content::Text { text, .. } => markdown(out, text, false),
            Content::Thinking {
                thinking, redacted, ..
            } => {
                if thinking.is_empty() && !*redacted {
                    continue;
                }
                out.push_str("<details class=thinking><summary>Thinking</summary>");
                if *redacted {
                    out.push_str("(redacted)");
                } else {
                    markdown(out, thinking, false);
                }
                out.push_str("</details>");
            }
            Content::ToolCall(call) => tool(out, call, turn.tool_results.get(&call.id)),
            Content::Other(_) => {}
        }
    }
    if let Some(error) = &turn.error {
        write!(out, "<p class=error>{}</p>", escape(error)).unwrap();
    }
    let u = &turn.message.usage;
    write!(
        out,
        "<footer>{} tokens · {} in · {} out · {} cache read · {} cache write · ${:.5}</footer>",
        u.total_tokens, u.input, u.output, u.cache_read, u.cache_write, u.cost.total
    )
    .unwrap();
}

fn tool(out: &mut String, call: &ToolCall, result: Option<&ToolResult>) {
    let class = if result.is_some_and(|r| r.is_error) {
        "error"
    } else {
        "tool"
    };
    write!(
        out,
        "<details class={class}><summary>{}",
        escape(&rai_protocol::tool_label(&call.name, &call.arguments, 100))
    )
    .unwrap();
    if let Some(ms) = result.and_then(|r| r.duration_ms) {
        write!(out, " · {}", duration(ms)).unwrap();
    }
    out.push_str("</summary>");
    code(out, &format!("{:#}", call.arguments), "json");
    if let Some(r) = result {
        if !r.content.is_empty() {
            code(out, &r.content, "");
        }
        for img in &r.images {
            image(out, img);
        }
    }
    out.push_str("</details>");
}
