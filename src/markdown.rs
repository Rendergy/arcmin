//! Kepler writes in Markdown. This turns it into HTML for the chat, with any raw HTML shown as
//! plain text so nothing in a reply can run as code inside Arcmin.

use pulldown_cmark::{html, CowStr, Event, Options, Parser};

pub fn to_html(markdown: &str) -> String {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let events = Parser::new_ext(markdown, options).map(|event| match event {
        Event::Html(t) | Event::InlineHtml(t) => Event::Text(CowStr::from(t.into_string())),
        other => other,
    });
    let mut out = String::new();
    html::push_html(&mut out, events);
    out
}
