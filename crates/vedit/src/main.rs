//! VEdit: eisukenakanishi.com のブログを書いて、そのまま公開する Mac アプリ。

mod scheduled;
mod state;
mod ui;

use std::borrow::Cow;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use dioxus::desktop::muda::accelerator::{Accelerator, Code, Modifiers};
use dioxus::desktop::muda::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use dioxus::desktop::tao::event::Event;
use dioxus::desktop::wry::http::Response;
use dioxus::desktop::{Config, LogicalSize, WindowBuilder};
use state::{ProtocolRoots, SharedRoots};

/// Finder の「このアプリで開く」で渡されたファイル (起動直後はまだ画面が無いので、ここに貯める)。
pub static OPENED_FILES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

pub const STYLE: &str = include_str!("style.css");
pub const BRIDGE_JS: &str = include_str!("bridge.js");

fn main() {
    // launchd から起動したとき: 予約投稿だけをして、ウインドウは出さない
    if std::env::args().any(|a| a == "--publish-due") {
        std::process::exit(scheduled::run_headless());
    }
    let roots: SharedRoots = Arc::new(Mutex::new(ProtocolRoots::default()));
    let proto_roots = roots.clone();
    ui::ROOTS.set(roots).ok();

    let window = WindowBuilder::new()
        .with_title("VEdit")
        .with_inner_size(LogicalSize::new(1480.0, 920.0))
        .with_min_inner_size(LogicalSize::new(1100.0, 640.0));

    let config = webview_config(proto_roots)
        .with_window(window)
        .with_menu(menu())
        .with_custom_event_handler(|event, _| {
            if let Event::Opened { urls } = event {
                let mut files = OPENED_FILES.lock().unwrap();
                files.extend(urls.iter().filter_map(|u| u.to_file_path().ok()));
            }
        });

    dioxus::LaunchBuilder::desktop().with_cfg(config).launch(ui::App);
}

/// どのウインドウにも共通の設定 (見た目・補助の script・プレビューの URL スキーム)。
/// プレビューを別ウインドウで開くときにも使う。
pub fn webview_config(roots: SharedRoots) -> Config {
    Config::new()
        .with_disable_context_menu(false)
        .with_background_color((22, 21, 20, 255))
        .with_data_directory(state::support_dir().join("webview"))
        // ページは文字コードの指定なしで返るので、UTF-8 を宣言する。さらに JS の日本語は \u で書き直し、
        // 文字コードの解釈に左右されないようにする (ボタンで入れる仮の文字が化けないように)。
        .with_custom_head(format!(
            "<meta charset=\"utf-8\"><style>{STYLE}</style><script>{}</script>",
            ascii_js(BRIDGE_JS)
        ))
        .with_custom_protocol("vedit-site", move |_id, req| site_response(&roots, req.uri().path()))
}

/// `vedit-site://localhost/パス` に、生成したサイト (なければ static/) のファイルを返す。
fn site_response(roots: &SharedRoots, raw_path: &str) -> Response<Cow<'static, [u8]>> {
    if std::env::var("VEDIT_DEBUG").is_ok() { eprintln!("vedit-site request {raw_path}"); }
    let path = percent_encoding::percent_decode_str(raw_path).decode_utf8_lossy().into_owned();
    if path == "/__quick" {
        return ok("text/html; charset=utf-8", vedit_core::preview::QUICK_SHELL.as_bytes().to_vec());
    }
    let rel = Path::new(path.trim_start_matches('/'));
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return not_found();
    }
    let (out, stat) = {
        let r = roots.lock().unwrap();
        (r.out_dir.clone(), r.static_dir.clone())
    };
    for base in [out, stat].into_iter().flatten() {
        let mut file = base.join(rel);
        if file.is_dir() {
            file = file.join("index.html");
        }
        if let Ok(data) = std::fs::read(&file) {
            let mime = mime(&file);
            let data = if mime.starts_with("text/html") { inject(data) } else { data };
            return ok(mime, data);
        }
    }
    not_found()
}

/// 生成したページに、スクロール位置を保つ・外のリンクをブラウザで開くための script を入れる。
fn inject(data: Vec<u8>) -> Vec<u8> {
    const SCRIPT: &str = r#"<script>
(() => {
  const key = 'vedit-scroll:' + location.pathname;
  addEventListener('load', () => { const y = sessionStorage.getItem(key); if (y) scrollTo(0, +y); });
  addEventListener('scroll', () => sessionStorage.setItem(key, String(scrollY)), { passive: true });
  document.addEventListener('click', (e) => {
    const a = e.target.closest && e.target.closest('a[href]');
    if (a && /^(https?:|mailto:)/.test(a.href)) a.target = '_top';
  }, true);
})();
</script>"#;
    let html = String::from_utf8_lossy(&data);
    match html.find("</head>") {
        Some(i) => format!("{}{SCRIPT}{}", &html[..i], &html[i..]).into_bytes(),
        None => format!("{SCRIPT}{html}").into_bytes(),
    }
}

fn ok(mime: &str, data: Vec<u8>) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .header("Content-Type", mime)
        .header("Cache-Control", "no-store")
        // 広告 (AdSense) や解析のスクリプトをプレビューで動かさない。
        // 手元の表示で広告が読まれると、表示回数の水増しになってしまう。
        .header("Content-Security-Policy", "script-src 'unsafe-inline' vedit-site:; frame-src 'none'")
        .body(Cow::Owned(data))
        .unwrap()
}

fn not_found() -> Response<Cow<'static, [u8]>> {
    Response::builder().status(404).body(Cow::Borrowed(&b"404 Not Found"[..])).unwrap()
}

fn mime(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("xml") => "application/xml; charset=utf-8",
        Some("json") => "application/json",
        Some("txt") => "text/plain; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        _ => "application/octet-stream",
    }
}

/// メニューバー。⌘N などはここで受けて、ui の use_muda_event_handler で処理する。
fn menu() -> Menu {
    let cmd = |code| Some(Accelerator::new(Some(Modifiers::SUPER), code));
    let item = |id: &str, title: &str, acc| MenuItem::with_id(id, title, true, acc);

    let app = Submenu::with_items(
        "VEdit",
        true,
        &[
            &PredefinedMenuItem::about(Some("VEdit について"), None),
            &PredefinedMenuItem::separator(),
            &item("settings", "設定…", cmd(Code::Comma)),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::hide(Some("VEdit を隠す")),
            &PredefinedMenuItem::hide_others(Some("ほかを隠す")),
            &PredefinedMenuItem::show_all(Some("すべてを表示")),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::quit(Some("VEdit を終了")),
        ],
    )
    .unwrap();
    let file = Submenu::with_items(
        "ファイル",
        true,
        &[
            &item("new", "新しい記事…", cmd(Code::KeyN)),
            &item("open", "ブログのフォルダを開く…", cmd(Code::KeyO)),
            &PredefinedMenuItem::separator(),
            &item("save", "保存", cmd(Code::KeyS)),
            &item("publish", "公開…", Some(Accelerator::new(Some(Modifiers::SUPER | Modifiers::SHIFT), Code::KeyP))),
            &PredefinedMenuItem::separator(),
            &item("reveal", "Finder で表示", None),
            &item("delete", "記事を削除…", None),
            &PredefinedMenuItem::close_window(Some("ウインドウを閉じる")),
        ],
    )
    .unwrap();
    let edit = Submenu::with_items(
        "編集",
        true,
        &[
            &PredefinedMenuItem::undo(Some("取り消す")),
            &PredefinedMenuItem::redo(Some("やり直す")),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::cut(Some("カット")),
            &PredefinedMenuItem::copy(Some("コピー")),
            &PredefinedMenuItem::paste(Some("ペースト")),
            &PredefinedMenuItem::select_all(Some("すべてを選択")),
        ],
    )
    .unwrap();
    let view = Submenu::with_items(
        "表示",
        true,
        &[
            &item("toggle-preview", "プレビューを表示 / 隠す", Some(Accelerator::new(Some(Modifiers::SUPER | Modifiers::ALT), Code::KeyP))),
            &item("preview-window", "プレビューを別ウインドウで表示 / 戻す", Some(Accelerator::new(Some(Modifiers::SUPER | Modifiers::ALT | Modifiers::SHIFT), Code::KeyP))),
            &item("toggle-inspector", "情報欄を表示 / 隠す", Some(Accelerator::new(Some(Modifiers::SUPER | Modifiers::ALT), Code::KeyI))),
            &item("zen", "集中モード", Some(Accelerator::new(Some(Modifiers::SUPER | Modifiers::SHIFT), Code::KeyF))),
            &PredefinedMenuItem::separator(),
            &item("split-left", "本文の欄を狭く", Some(Accelerator::new(Some(Modifiers::SUPER | Modifiers::ALT), Code::ArrowLeft))),
            &item("split-right", "本文の欄を広く", Some(Accelerator::new(Some(Modifiers::SUPER | Modifiers::ALT), Code::ArrowRight))),
            &item("split-reset", "本文とプレビューを同じ幅に", Some(Accelerator::new(Some(Modifiers::SUPER | Modifiers::ALT), Code::Digit0))),
            &PredefinedMenuItem::separator(),
            &item("reload", "読み直す", Some(Accelerator::new(Some(Modifiers::SUPER), Code::KeyR))),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::fullscreen(Some("フルスクリーン")),
        ],
    )
    .unwrap();
    let window = Submenu::with_items(
        "ウインドウ",
        true,
        &[&PredefinedMenuItem::minimize(Some("しまう")), &PredefinedMenuItem::maximize(Some("拡大/縮小"))],
    )
    .unwrap();
    let m = Menu::new();
    m.append_items(&[&app, &file, &edit, &view, &window]).unwrap();
    m
}

/// ASCII 以外の文字を JS の \uXXXX に書き直す (BMP の外はサロゲートペア)。
/// 文字列・コメント・正規表現のどこにあっても意味は変わらない。
fn ascii_js(src: &str) -> String {
    let mut out = String::with_capacity(src.len() * 2);
    for c in src.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut buf = [0u16; 2];
            for unit in c.encode_utf16(&mut buf) {
                out.push_str(&format!("\\u{:04x}", unit));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::ascii_js;

    #[test]
    fn ascii_js_escapes_non_ascii() {
        assert_eq!(ascii_js("a('太字')"), "a('\\u592a\\u5b57')");
        assert_eq!(ascii_js("😀"), "\\ud83d\\ude00");
        assert!(ascii_js(super::BRIDGE_JS).is_ascii());
    }
}
