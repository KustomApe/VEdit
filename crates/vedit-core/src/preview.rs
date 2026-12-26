//! プレビュー用の HTML。

use crate::post::{PostDocument, Status, display_date};

/// sitegen と同じ設定で Markdown を HTML にする。
pub fn render_markdown(md: &str) -> String {
    use pulldown_cmark::{Options, Parser, html};
    let opts = Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut out = String::new();
    html::push_html(&mut out, Parser::new_ext(md, opts));
    // `//host/...` (プロトコル省略) は https で読む
    out.replace("src=\"//", "src=\"https://").replace("href=\"//", "href=\"https://")
}

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// 簡易プレビューの中身 (タイトル・日付・カテゴリ・本文・タグ)。
pub fn quick_article(doc: &PostDocument) -> String {
    let mut h = format!(
        "<h1 class=\"entry-title\">{}",
        escape(if doc.title.is_empty() { "(タイトルなし)" } else { &doc.title })
    );
    match doc.status() {
        Status::Draft | Status::Private | Status::Unlisted => {
            h += &format!(" <span class=\"draft\">{}</span>", doc.status().label());
        }
        Status::Public => {}
    }
    h += &format!("</h1><p class=\"entry-meta meta\"><time>{}</time>", escape(&display_date(&doc.date)));
    if let Some(u) = doc.updated.as_deref().filter(|u| !u.is_empty()) {
        h += &format!("（更新: <time>{}</time>）", escape(&display_date(u)));
    }
    for c in &doc.categories {
        h += &format!("<a class=\"badge\">{}</a>", escape(c));
    }
    h += "</p><div class=\"entry-content content\">";
    h += &render_markdown(&doc.body);
    h += "</div>";
    if !doc.tags.is_empty() {
        h += "<p class=\"tags\">";
        for t in &doc.tags {
            h += &format!("<a>#{}</a>", escape(t));
        }
        h += "</p>";
    }
    h
}

/// 簡易プレビューの枠。親のページから postMessage で中身を受け取って差し替える。
pub const QUICK_SHELL: &str = r#"<!DOCTYPE html>
<html lang="ja"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<link rel="stylesheet" href="/css/style.css">
<style>
  body { margin: 0; }
  .vedit-page { max-width: 820px; margin: 0 auto; padding: 24px 28px 64px; }
  .vedit-page .badge, .vedit-page .tags a { margin-right: .6em; }
</style>
<script>
  addEventListener('message', (e) => {
    const d = e.data || {};
    if (d.html !== undefined) document.getElementById('a').innerHTML = d.html;
    if (d.scroll !== undefined) {
      const max = document.documentElement.scrollHeight - innerHeight;
      scrollTo(0, Math.max(0, max * d.scroll));
    }
  });
  addEventListener('load', () => parent.postMessage({ quickReady: true }, '*'));
</script>
</head><body>
<div class="container"><main class="main vedit-page"><article class="entry post" id="a"></article></main></div>
</body></html>"#;
