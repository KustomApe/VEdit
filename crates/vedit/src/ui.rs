//! 画面: 一覧・本文の欄・プレビュー・情報欄・各種のシート。

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use base64_lite::decode as b64decode;
use dioxus::desktop::tao::event::{Event, WindowEvent};
use dioxus::desktop::{DesktopContext, LogicalSize, WindowBuilder, use_muda_event_handler, use_wry_event_handler};
use dioxus::prelude::*;
use serde::Deserialize;
use tokio::sync::{mpsc, watch};
use vedit_core::post::{Status, display_date, display_date_time, from_local_input, now_string, parse_date, suggest_schedule_input};
use vedit_core::repo::{slug_is_valid, suggest_slug};
use vedit_core::shell::{self, Change};
use vedit_core::{PostDocument, PostKind, preview};

use crate::state::{AppState, BuildState, ListView, Modal, Phase, PreviewMode, Publisher, Settings, SharedRoots, Source, encode_path};

pub static ROOTS: OnceLock<SharedRoots> = OnceLock::new();

#[component]
pub fn App() -> Element {
    let state = use_context_provider(|| AppState::new(ROOTS.get().cloned().unwrap_or_default()));
    use_hook(move || {
        state.start();
        state.sync_agent();
    });

    // 予約の時刻を過ぎた下書きを公開する (開いている間。閉じている間は launchd のエージェント)
    use_future(move || async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(20)).await;
            state.run_scheduled();
        }
    });
    let desktop = use_hook(dioxus::desktop::window);

    // メニュー
    use_muda_event_handler(move |e| match e.id.0.as_str() {
        "new" if state.repo.peek().is_some() => state.modal.clone().set(Modal::NewPost),
        "open" => state.choose_repo(),
        "save" => state.save(),
        "publish" if state.repo.peek().is_some() => {
            state.save_if_needed();
            state.modal.clone().set(Modal::Publish);
        }
        "settings" => state.modal.clone().set(Modal::Settings),
        "delete" if state.open.peek().is_some() => state.modal.clone().set(Modal::Delete),
        "reveal" => reveal(state),
        "reload" => state.refresh_from_disk(),
        "toggle-preview" => {
            let mut s = state.settings;
            let v = !s.peek().show_preview;
            s.write().show_preview = v;
            s.peek().save();
        }
        // 集中モードでは編集の画面のプレビューが隠れているので、戻すと消えたように見える。切り替えない
        "preview-window" if !*state.zen.peek() => toggle_preview_window(state),
        "zen" if state.repo.peek().is_some() => toggle_zen(state, &desktop),
        "split-left" => nudge_ratio(state, -RATIO_STEP),
        "split-right" => nudge_ratio(state, RATIO_STEP),
        "split-reset" => set_ratio(state, 0.5),
        "toggle-inspector" => {
            let mut s = state.settings;
            let v = !s.peek().show_inspector;
            s.write().show_inspector = v;
            s.peek().save();
        }
        _ => {}
    });

    // アプリに戻ったら読み直し、離れたら保存する。閉じる前にも保存する。
    use_wry_event_handler(move |event, _| {
        if let Event::WindowEvent { event, .. } = event {
            match event {
                WindowEvent::Focused(true) => state.refresh_from_disk(),
                WindowEvent::Focused(false) | WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                    state.save_if_needed();
                }
                _ => {}
            }
        }
    });

    // Finder から渡されたファイルを開く
    use_future(move || async move {
        loop {
            let files: Vec<PathBuf> = std::mem::take(&mut *crate::OPENED_FILES.lock().unwrap());
            if let Some(f) = files.iter().find(|f| f.extension().is_some_and(|e| e == "md")) {
                state.open_file(f);
            }
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        }
    });

    // 本文の欄に貼り付け・ドロップされた画像を受け取る
    use_future(move || async move {
        #[derive(Deserialize)]
        struct Pasted {
            name: String,
            data: String,
        }
        let mut ev = document::eval(
            "window.__veditSend = (m) => dioxus.send(m); await new Promise(() => {});",
        );
        while let Ok(p) = ev.recv::<Pasted>().await {
            let Some(bytes) = b64decode(&p.data) else { continue };
            if let Some(md) = state.import_image(&p.name, &bytes) {
                let js = format!("window.vedit.insert({})", serde_json::to_string(&(md + "\n")).unwrap());
                document::eval(&js);
            }
        }
    });

    // 編集したら少し待って保存する
    use_effect(move || {
        let _ = state.doc.read();
        if state.is_dirty() {
            state.schedule_autosave();
        }
    });

    let has_repo = state.repo.read().is_some();
    let zen = *state.zen.read();
    let detached = {
        let s = state.settings.read();
        has_repo && s.show_preview && s.preview_window
    };
    rsx! {
        if has_repo {
            div {
                class: if zen { "app zen" } else { "app" },
                // 集中モードは Esc で出る (日本語入力の変換中の Esc は変換を取り消すだけ)
                onkeydown: move |e| {
                    if e.key() == Key::Escape && !e.is_composing() && *state.zen.peek() {
                        e.prevent_default();
                        toggle_zen(state, &dioxus::desktop::window());
                    }
                },
                Sidebar {}
                Detail {}
            }
        } else {
            Welcome {}
        }
        if detached { DetachedPreview {} }
        ErrorBanner {}
        match *state.modal.read() {
            Modal::NewPost => rsx! { NewPostSheet {} },
            Modal::Publish => rsx! { PublishSheet {} },
            Modal::Settings => rsx! { SettingsSheet {} },
            Modal::Delete => rsx! { DeleteSheet {} },
            Modal::None => rsx! {},
        }
    }
}

fn reveal(state: AppState) {
    if let Some(o) = state.open.peek().as_ref() {
        let path = match &o.source {
            Source::File(path) => path.clone(),
            Source::Draft(id) => state.draft_store().path(id),
        };
        let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
    }
}

fn open_url(url: &str) {
    let _ = std::process::Command::new("open").arg(url).spawn();
}

/// アプリのアイコン (packaging/AppIcon.svg) の筆の V。色は文字の色に合わせる。
const BRUSH_V: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="262 206 510 584" aria-hidden="true"><defs><filter id="wv-ink" x="-10%" y="-10%" width="120%" height="120%"><feTurbulence type="fractalNoise" baseFrequency="0.035" numOctaves="3" seed="7"/><feDisplacementMap in="SourceGraphic" scale="16" xChannelSelector="R" yChannelSelector="G"/></filter></defs><path d="M292 300 C300 270 370 262 408 284 C430 298 432 320 438 340 L540 640 L650 330 C668 290 700 260 742 236 C712 280 690 330 676 380 L560 720 C548 752 512 760 492 730 L318 352 C306 330 288 318 292 300 Z" fill="currentColor" filter="url(#wv-ink)"/></svg>"##;

#[component]
fn Welcome() -> Element {
    let state = use_context::<AppState>();
    rsx! {
        div { class: "welcome",
            div { class: "welcome-icon", dangerous_inner_html: BRUSH_V }
            h2 { "ブログのフォルダを選んでください" }
            p { class: "muted", "site.toml と content/ のあるフォルダ (例: ~/dev/eisukenakanishi.com)" }
            button { class: "primary large", onclick: move |_| state.choose_repo(), "フォルダを選ぶ…" }
        }
    }
}

#[component]
fn ErrorBanner() -> Element {
    let mut state = use_context::<AppState>();
    let Some(msg) = state.error.read().clone() else { return rsx! {} };
    rsx! {
        div { class: "error-banner",
            span { span { class: "warn", "⚠︎" } "{msg}" }
            button { onclick: move |_| state.error.set(None), "閉じる" }
        }
    }
}

// MARK: - 一覧

#[component]
fn Sidebar() -> Element {
    let mut state = use_context::<AppState>();
    let view = *state.view.read();
    let q = state.search.read().trim().to_lowercase();
    let open_source = state.open.read().as_ref().map(|o| o.source.clone());
    let is_open = |s: &Source| open_source.as_ref() == Some(s);
    let dirty = state.is_dirty();
    // 状態で絞り込む (None はすべて)
    let mut filter = use_signal(|| None::<Status>);
    let current = filter();
    let all = state.summaries.read().clone();
    let count_of = |st: Status| all.iter().filter(|s| s.error.is_none() && s.status == st).count();
    let items: Vec<_> = all
        .iter()
        .filter(|s| current.is_none_or(|f| s.error.is_none() && s.status == f))
        .filter(|s| q.is_empty() || s.title.to_lowercase().contains(&q) || s.file_name().to_lowercase().contains(&q))
        .map(|s| (Source::File(s.path.clone()), s.clone()))
        .collect();
    // ローカルの下書き (id・種類・題・最後に保存した日・読めない理由)
    let title_of = |d: &vedit_core::LocalDraft| d.document().map(|x| x.title).unwrap_or_default();
    let titles: Vec<String> = state.drafts.read().iter().map(title_of).collect();
    let drafts: Vec<_> = state
        .drafts
        .read()
        .iter()
        .filter(|_| view == ListView::Drafts)
        .map(|d| {
            let (title, error) = match d.document() {
                Ok(doc) => (doc.title, None),
                Err(e) => (format!("{}.md", d.id), Some(format!("{e:#}"))),
            };
            let mut saved = d.modified.format("%Y/%m/%d %H:%M").to_string();
            // 同じ題が並ぶとき (両方を残したときなど) は、ファイル名で見分けられるようにする
            if titles.iter().filter(|t| **t == title).count() > 1 {
                saved = format!("{saved}  {}.md", d.id);
            }
            let title = if title.is_empty() { "(タイトルなし)".to_string() } else { title };
            let scheduled = d.document().ok().and_then(|x| x.schedule).map(|s| match s.error {
                Some(_) => ("予約投稿に失敗".to_string(), true),
                // 今年でなければ年も出す
                None => (format!("予約 {}", parse_date(&s.at).map_or(s.at.clone(), |t| {
                    let fmt = if now_string().starts_with(&t.format("%Y").to_string()) { "%-m/%-d %H:%M" } else { "%Y/%-m/%-d %H:%M" };
                    t.format(fmt).to_string()
                })), false),
            });
            (Source::Draft(d.id.clone()), d.id.clone(), d.kind, title, saved, error, scheduled)
        })
        .filter(|d| q.is_empty() || d.3.to_lowercase().contains(&q))
        .collect();
    let count = items.len() + drafts.len();
    let filter_options: Vec<(String, String)> = std::iter::once(("all".to_string(), format!("すべて ({})", all.len())))
        .chain(Status::ALL.iter().map(|st| (format!("{st:?}"), format!("{} ({})", st.label(), count_of(*st)))))
        .collect();
    let filter_value = current.map_or("all".to_string(), |s| format!("{s:?}"));

    rsx! {
        aside { class: "sidebar",
            div { class: "segmented list-view",
                for v in ListView::ALL {
                    button {
                        class: if v == view { "on" } else { "" },
                        onclick: move |_| state.set_view(v),
                        "{v.label()}"
                    }
                }
            }
            input {
                class: "search",
                r#type: "search",
                placeholder: "タイトルで検索",
                value: "{state.search}",
                oninput: move |e| state.search.set(e.value()),
            }
            if view != ListView::Drafts {
                div { class: "filter-row",
                    select {
                        class: "status-filter",
                        title: "状態で絞り込む",
                        value: "{filter_value}",
                        onchange: move |e| filter.set(Status::ALL.into_iter().find(|s| format!("{s:?}") == e.value())),
                        for (v, label) in filter_options {
                            option { key: "{v}", value: "{v}", selected: v == filter_value, "{label}" }
                        }
                    }
                }
            }
            ul { class: "post-list",
                if view == ListView::Drafts && count == 0 {
                    p { class: "muted small list-empty",
                        if q.is_empty() { "公開するまでブログに入らない下書きです。「＋ 新規」で作ると、ここに入ります。" } else { "見つかりません。" }
                    }
                }
                for (source, id, kind, title, saved, error, scheduled) in drafts {
                    li {
                        key: "draft-{id}",
                        class: if is_open(&source) { "selected" } else { "" },
                        onclick: {
                            let source = source.clone();
                            move |_| state.select(&source)
                        },
                        div { class: "row-title",
                            "{title}"
                            if dirty && is_open(&source) { span { class: "dot", "●" } }
                        }
                        div { class: "row-meta",
                            span { "{saved}" }
                            if kind == PostKind::Page { span { class: "badge-status", "{kind.label()}" } }
                            if let Some((label, failed)) = scheduled {
                                span { class: if failed { "badge-status badge-scheduled failed" } else { "badge-status badge-scheduled" }, "{label}" }
                            }
                        }
                        if let Some(err) = error { div { class: "row-error", "{err}" } }
                    }
                }
                for (source, s) in items {
                    li {
                        key: "{s.path.display()}",
                        class: if is_open(&source) { "selected" } else { "" },
                        onclick: {
                            let source = source.clone();
                            move |_| state.select(&source)
                        },
                        div { class: "row-title",
                            if s.error.is_some() { span { class: "warn", "⚠︎ " } }
                            {if s.title.is_empty() { s.file_name() } else { s.title.clone() }}
                            if dirty && is_open(&source) { span { class: "dot", "●" } }
                        }
                        div { class: "row-meta",
                            if let Some(d) = s.date { span { "{d.format(\"%Y/%m/%d\")}" } }
                            if s.error.is_none() && s.status != Status::Public {
                                span { class: "badge-status status-{s.status:?}", "{s.status.label()}" }
                            }
                        }
                        if let Some(err) = &s.error { div { class: "row-error", "{err}" } }
                    }
                }
            }
            div { class: "sidebar-foot",
                span { class: "muted", "{count} 件" }
                button { class: "icon", title: "読み直す (⌘R)", onclick: move |_| state.refresh_from_disk(), "↻" }
            }
        }
    }
}

// MARK: - 編集の画面

#[component]
fn Detail() -> Element {
    let mut state = use_context::<AppState>();
    let settings = state.settings.read().clone();
    let has_doc = state.doc.read().is_some();
    let title = state.doc.read().as_ref().map(|d| d.title.clone()).unwrap_or_default();
    let subtitle = if state.is_dirty() {
        "編集中".to_string()
    } else if let Some(t) = state.last_saved.read().as_ref() {
        format!("保存しました {t}")
    } else if let Some(n) = state.sync_note.read().as_ref() {
        n.clone()
    } else {
        String::new()
    };

    let inline_preview = settings.show_preview && !settings.preview_window;
    let ratio = Settings::clamp_ratio(settings.editor_ratio);
    let mut split_width = use_signal(|| 0.0f64);
    let mut drag = use_signal(|| None::<(f64, f64)>);

    let mut toggle = move |f: fn(&mut crate::state::Settings)| {
        f(&mut state.settings.write());
        state.settings.peek().save();
    };

    rsx! {
        section { class: "detail",
            header { class: "toolbar",
                div { class: "doc-title",
                    if has_doc {
                        input {
                            class: "title title-edit",
                            r#type: "text",
                            placeholder: "(タイトルなし)",
                            title: "タイトル (Enter で本文へ)",
                            spellcheck: "false",
                            value: "{title}",
                            oninput: move |e| {
                                if let Some(d) = state.doc.write().as_mut() {
                                    d.title = e.value();
                                }
                            },
                            onkeydown: move |e| {
                                if e.key() == Key::Enter && !e.is_composing() {
                                    e.prevent_default();
                                    document::eval("const t = document.getElementById('editor'); if (t) t.focus();");
                                }
                            },
                        }
                    } else {
                        span { class: "title", "VEdit" }
                    }
                    span { class: "subtitle", "{subtitle}" }
                }
                div { class: "tools",
                    button { title: "新しい記事 (⌘N)", onclick: move |_| state.modal.set(Modal::NewPost), "＋ 新規" }
                    if has_doc {
                        button {
                            title: "集中モード: 本文の欄だけにする (⇧⌘F、Esc で戻る)",
                            onclick: move |_| toggle_zen(state, &dioxus::desktop::window()),
                            "集中"
                        }
                    }
                    button {
                        class: if settings.show_preview { "toggle on" } else { "toggle" },
                        title: "プレビュー (⌥⌘P)",
                        onclick: move |_| toggle(|s| s.show_preview = !s.show_preview),
                        "プレビュー"
                    }
                    button {
                        class: "primary",
                        title: "Git にコミットしてサイトへ転送 (⇧⌘P)",
                        onclick: move |_| {
                            state.save_if_needed();
                            state.modal.set(Modal::Publish);
                        },
                        "公開…"
                    }
                    button {
                        class: if settings.show_inspector { "toggle on" } else { "toggle" },
                        title: "情報欄 (⌥⌘I)",
                        onclick: move |_| toggle(|s| s.show_inspector = !s.show_inspector),
                        "情報"
                    }
                }
            }
            if has_doc {
                div { class: "panes",
                    div {
                        class: "split",
                        onresize: move |e| {
                            if let Ok(size) = e.get_border_box_size() {
                                split_width.set(size.width);
                            }
                        },
                        div { class: "split-cell editor-cell", style: if inline_preview { "flex: {ratio} 1 0" } else { "flex: 1 1 0" },
                            Editor {}
                        }
                        if inline_preview {
                            div {
                                class: "split-divider",
                                title: "ドラッグ・スクロールで幅を変える (⌥⌘← / ⌥⌘→、ダブルクリックか ⌥⌘0 で同じ幅に)",
                                onmousedown: move |e| {
                                    e.prevent_default();
                                    let r0 = state.settings.peek().editor_ratio;
                                    drag.set(Some((e.client_coordinates().x, r0)));
                                },
                                ondoubleclick: move |_| set_ratio(state, 0.5),
                                onwheel: move |e| {
                                    let w = *split_width.peek();
                                    if w <= 0.0 { return; }
                                    let v = e.delta().strip_units();
                                    let unit = match e.delta() {
                                        dioxus::html::geometry::WheelDelta::Pixels(_) => 1.0,
                                        dioxus::html::geometry::WheelDelta::Lines(_) => 16.0,
                                        dioxus::html::geometry::WheelDelta::Pages(_) => w,
                                    };
                                    let d = if v.x.abs() > v.y.abs() { v.x } else { v.y } * unit;
                                    nudge_ratio(state, d / w);
                                },
                            }
                            div { class: "split-cell preview-cell", style: "flex: {1.0 - ratio} 1 0",
                                PreviewPane {}
                            }
                        }
                    }
                    if settings.show_inspector { Inspector {} }
                }
                if *state.zen.read() { ZenStatus { subtitle: subtitle.clone() } }
                // ドラッグの間は全体を覆って、プレビューの iframe にマウスを取られないようにする
                if let Some((x0, r0)) = drag() {
                    div {
                        class: "split-drag",
                        onmousemove: move |e| {
                            let w = *split_width.peek();
                            if w > 0.0 {
                                set_ratio_live(state, r0 + (e.client_coordinates().x - x0) / w);
                            }
                        },
                        onmouseup: move |_| {
                            drag.set(None);
                            state.settings.peek().save();
                        },
                    }
                }
            } else {
                div { class: "empty",
                    h3 { "記事を選んでください" }
                    p { class: "muted", "左の一覧から選ぶか、⌘N で新しい記事を作ります。" }
                }
            }
        }
    }
}

/// ⌥⌘← / ⌥⌘→ で動かす幅の割合
const RATIO_STEP: f64 = 0.05;

/// 本文の欄の幅を変える (ドラッグの途中。保存はしない)。
fn set_ratio_live(state: AppState, r: f64) -> bool {
    let r = Settings::clamp_ratio(r);
    let mut s = state.settings;
    if (s.peek().editor_ratio - r).abs() < 1e-4 {
        return false;
    }
    s.write().editor_ratio = r;
    true
}

/// 本文の欄の幅を今より d だけ変える。
fn nudge_ratio(state: AppState, d: f64) {
    let r = state.settings.peek().editor_ratio;
    set_ratio(state, r + d);
}

/// 本文の欄の幅を変えて、少し待って保存する (スクロールで続けて変わるので、一度にまとめる)。
fn set_ratio(state: AppState, r: f64) {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    if !set_ratio_live(state, r) {
        return;
    }
    let n = SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    dioxus::core::spawn_forever(async move {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        if SEQ.load(Ordering::Relaxed) == n {
            state.settings.peek().save();
        }
    });
}

#[component]
fn Editor() -> Element {
    let mut state = use_context::<AppState>();
    let key = *state.editor_key.read();
    // 欄を作り直すときだけ中身を渡す (打っている間は欄の中身が正。日本語入力を邪魔しない)
    let initial = use_memo(move || {
        let _ = state.editor_key.read();
        state.doc.peek().as_ref().map(|d| d.body.clone()).unwrap_or_default()
    });
    rsx! {
        div { class: "editor-pane",
            MarkdownBar {}
            // key は繰り返しの中でだけ効く。無いと、一度打った欄に前の記事の本文が残る
            for key in [key] {
                textarea {
                    key: "{key}",
                    id: "editor",
                    spellcheck: "false",
                    autocomplete: "off",
                    initial_value: "{initial}",
                    oninput: move |e| {
                        if let Some(d) = state.doc.write().as_mut() {
                            d.body = e.value();
                        }
                    },
                }
            }
        }
    }
}

/// 書式のボタン。押すと bridge.js の window.vedit.format が Markdown を入れる (data-md で受ける)。
/// None は区切り。
const MD_BUTTONS: &[Option<(&str, &str, &str)>] = &[
    Some(("h2", "見出し", r#"<b class="md-text">H2</b>"#)),
    Some(("h3", "小見出し", r#"<b class="md-text">H3</b>"#)),
    None,
    Some(("bold", "太字 (⌘B)", r#"<b class="md-text md-bold">B</b>"#)),
    Some(("italic", "斜体 (⌘I)", r#"<i class="md-text md-italic">I</i>"#)),
    Some(("strike", "打ち消し線", r#"<s class="md-text">S</s>"#)),
    Some(("code", "コード", r#"<svg viewBox="0 0 16 16"><path d="M5.5 4 1.8 8l3.7 4M10.5 4l3.7 4-3.7 4"/></svg>"#)),
    None,
    Some(("link", "リンク (⌘K)", r#"<svg viewBox="0 0 16 16"><path d="M6.6 9.4a3 3 0 0 0 4.2 0l2.3-2.3a3 3 0 0 0-4.2-4.2l-.9.9M9.4 6.6a3 3 0 0 0-4.2 0L2.9 8.9a3 3 0 0 0 4.2 4.2l.9-.9"/></svg>"#)),
    Some(("image", "画像を入れる", r#"<svg viewBox="0 0 16 16"><rect x="2" y="3" width="12" height="10" rx="1.5"/><circle cx="5.8" cy="6.6" r="1.1"/><path d="m2.5 12 3.8-3.6 2.6 2.3 2-1.7 2.6 2.5"/></svg>"#)),
    None,
    Some(("ul", "箇条書き", r#"<svg viewBox="0 0 16 16"><path d="M6 4h8M6 8h8M6 12h8"/><circle cx="2.8" cy="4" r=".9" class="fill"/><circle cx="2.8" cy="8" r=".9" class="fill"/><circle cx="2.8" cy="12" r=".9" class="fill"/></svg>"#)),
    Some(("ol", "番号付きの箇条書き", r#"<svg viewBox="0 0 16 16"><path d="M6.5 4h7.5M6.5 8h7.5M6.5 12h7.5M2.2 2.8l1-.6v3.3M1.9 9.4c.2-.6.7-.9 1.2-.9.6 0 1 .4 1 .9 0 .8-1.3 1.3-2.2 2.2h2.3"/></svg>"#)),
    Some(("task", "チェックリスト", r#"<svg viewBox="0 0 16 16"><rect x="2" y="2.5" width="11" height="11" rx="2"/><path d="m5 8 2 2 3.5-4"/></svg>"#)),
    Some(("quote", "引用", r#"<svg viewBox="0 0 16 16"><path d="M3 3v10M6.5 5h7M6.5 8h7M6.5 11h5"/></svg>"#)),
    None,
    Some(("codeblock", "コードブロック", r#"<svg viewBox="0 0 16 16"><rect x="1.8" y="2.5" width="12.4" height="11" rx="1.5"/><path d="M6 6.5 4.3 8 6 9.5M10 6.5l1.7 1.5L10 9.5"/></svg>"#)),
    Some(("table", "表", r#"<svg viewBox="0 0 16 16"><rect x="1.8" y="2.5" width="12.4" height="11" rx="1.5"/><path d="M1.8 6.2h12.4M1.8 9.8h12.4M6 6.2v7.3"/></svg>"#)),
    Some(("hr", "区切り線", r#"<svg viewBox="0 0 16 16"><path d="M1.8 8h12.4"/><path d="M5 4.5h6M5 11.5h6" class="thin"/></svg>"#)),
];

#[component]
fn MarkdownBar() -> Element {
    rsx! {
        div { class: "md-bar", role: "toolbar", aria_label: "書式",
            for (i, b) in MD_BUTTONS.iter().enumerate() {
                if let Some((name, label, icon)) = b {
                    button {
                        key: "{name}",
                        class: "md-button",
                        "data-md": "{name}",
                        title: "{label}",
                        aria_label: "{label}",
                        tabindex: "-1",
                        dangerous_inner_html: "{icon}",
                    }
                } else {
                    span { key: "sep{i}", class: "md-sep" }
                }
            }
        }
    }
}

// MARK: - プレビュー

/// プレビューに出すものの一式。別ウインドウには、これを channel で送る。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PreviewSnapshot {
    pub has_doc: bool,
    pub title: String,
    pub mode: PreviewMode,
    pub site_src: String,
    pub generation: u64,
    pub build: Option<BuildState>,
    pub dirty: bool,
    /// 「すぐ反映」のときだけ作る
    pub quick_html: String,
}

/// 今の状態からプレビューの中身を作る (読んだ signal が変わると、呼んだ側が作り直される)。
fn preview_snapshot(state: AppState) -> PreviewSnapshot {
    let mode = state.settings.read().preview_mode;
    let generation = *state.build_generation.read();
    let site_src = {
        let repo = state.repo.read();
        let open = state.open.read();
        match (repo.as_ref(), open.as_ref()) {
            (Some(r), Some(o)) => format!("vedit-site://localhost{}?g={generation}", encode_path(&r.site_path(&o.saved, o.kind))),
            _ => String::new(),
        }
    };
    let doc = state.doc.read();
    PreviewSnapshot {
        has_doc: doc.is_some(),
        title: doc.as_ref().map(|d| d.title.clone()).unwrap_or_default(),
        mode,
        site_src,
        generation,
        build: Some(state.build_state.read().clone()),
        dirty: state.is_dirty(),
        quick_html: match (mode, doc.as_ref()) {
            (PreviewMode::Quick, Some(d)) => preview::quick_article(d),
            _ => String::new(),
        },
    }
}

fn set_preview_mode(state: AppState, m: PreviewMode) {
    let mut s = state.settings;
    s.write().preview_mode = m;
    s.peek().save();
}

/// 集中モードに入る / 出る。入るときは本文の欄だけを残してフルスクリーンにし、
/// 出るときは、こちらでフルスクリーンにしたときだけ元に戻す。
fn toggle_zen(state: AppState, desktop: &DesktopContext) {
    use dioxus::desktop::tao::window::Fullscreen;
    let mut zen = state.zen;
    let mut entered_fullscreen = state.zen_fullscreen;
    if *zen.peek() {
        zen.set(false);
        if *entered_fullscreen.peek() {
            desktop.window.set_fullscreen(None);
            entered_fullscreen.set(false);
        }
    } else {
        zen.set(true);
        let already = desktop.window.fullscreen().is_some();
        if !already {
            desktop.window.set_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        entered_fullscreen.set(!already);
        document::eval("setTimeout(() => { const t = document.getElementById('editor'); if (t) t.focus(); }, 50)");
    }
}

/// 集中モードの下に薄く出す、字数と保存の様子。
#[component]
fn ZenStatus(subtitle: String) -> Element {
    let state = use_context::<AppState>();
    let chars = state
        .doc
        .read()
        .as_ref()
        .map(|d| d.body.chars().filter(|c| !c.is_whitespace()).count())
        .unwrap_or(0);
    rsx! {
        div { class: "zen-status",
            span { "{chars} 字" }
            if !subtitle.is_empty() { span { "{subtitle}" } }
            button {
                class: "zen-exit",
                title: "集中モードを出る (Esc / ⇧⌘F)",
                onclick: move |_| toggle_zen(state, &dioxus::desktop::window()),
                "Esc で戻る"
            }
        }
    }
}

fn toggle_preview_window(state: AppState) {
    let mut s = state.settings;
    let v = !s.peek().preview_window;
    let mut w = s.write();
    w.preview_window = v;
    w.show_preview = true;
    drop(w);
    s.peek().save();
}

/// 編集の画面の中のプレビュー。
#[component]
fn PreviewPane() -> Element {
    let state = use_context::<AppState>();
    let snap = preview_snapshot(state);
    rsx! {
        PreviewBody {
            snap,
            detached: false,
            on_mode: move |m| set_preview_mode(state, m),
            on_window: move |_| toggle_preview_window(state),
        }
    }
}

/// プレビューの見た目 (編集の画面の中と別ウインドウとで同じものを使う)。
/// 「すぐ反映」の中身は、この部品があるウインドウの bridge.js に渡す。
#[component]
fn PreviewBody(snap: PreviewSnapshot, detached: bool, on_mode: EventHandler<PreviewMode>, on_window: EventHandler<()>) -> Element {
    let mut show_log = use_signal(|| false);
    let mode = snap.mode;
    let quick_html = snap.quick_html.clone();
    use_effect(use_reactive!(|mode, quick_html| {
        if mode == PreviewMode::Quick {
            document::eval(&format!("window.vedit && window.vedit.setQuick({})", serde_json::to_string(&quick_html).unwrap()));
        }
    }));

    let build = snap.build.clone().unwrap_or(BuildState::Idle);
    let generation = snap.generation;
    let site_src = snap.site_src.clone();
    rsx! {
        div { class: "preview-pane",
            div { class: "preview-bar",
                div { class: "segmented small",
                    button { class: if mode == PreviewMode::Site { "on" } else { "" }, onclick: move |_| on_mode.call(PreviewMode::Site), "サイトの見た目" }
                    button { class: if mode == PreviewMode::Quick { "on" } else { "" }, onclick: move |_| on_mode.call(PreviewMode::Quick), "すぐ反映" }
                }
                div { class: "row",
                    if mode == PreviewMode::Site {
                        match &build {
                            BuildState::Building => rsx! { span { class: "muted", "生成中…" } },
                            BuildState::Failed(_) => rsx! {
                                button { class: "warn-button", onclick: move |_| show_log.toggle(), "⚠︎ 生成に失敗" }
                            },
                            _ if snap.dirty => rsx! { span { class: "muted", "保存すると反映" } },
                            _ => rsx! {},
                        }
                    }
                    button {
                        class: "icon window-button",
                        title: if detached { "編集の画面に戻す (⇧⌥⌘P)" } else { "別ウインドウで表示 (⇧⌥⌘P)" },
                        onclick: move |_| on_window.call(()),
                        dangerous_inner_html: if detached { WINDOW_IN_ICON } else { WINDOW_OUT_ICON },
                    }
                }
            }
            if !snap.has_doc {
                div { class: "preview-wait", "記事を選ぶと、ここに表示します。" }
            } else if mode == PreviewMode::Site {
                if generation == 0 {
                    div { class: "preview-wait",
                        if let BuildState::Failed(_) = build { "サイトを生成できませんでした。" } else { "サイトを生成しています…（初回は sitegen のビルドで時間がかかります）" }
                    }
                } else {
                    iframe { class: "preview-frame", src: "{site_src}" }
                }
            } else {
                iframe { id: "quick", class: "preview-frame", src: "vedit-site://localhost/__quick" }
            }
            if show_log() {
                if let BuildState::Failed(log) = &build {
                    pre { class: "build-log", onclick: move |_| show_log.set(false), "{log}" }
                }
            }
        }
    }
}

const WINDOW_OUT_ICON: &str = r#"<svg viewBox="0 0 16 16"><path d="M9 2.5h4.5V7M13.5 2.5 8 8M7 3.5H4A1.5 1.5 0 0 0 2.5 5v7A1.5 1.5 0 0 0 4 13.5h7a1.5 1.5 0 0 0 1.5-1.5V9"/></svg>"#;
const WINDOW_IN_ICON: &str = r#"<svg viewBox="0 0 16 16"><path d="M12.5 8.5H8V4M8 8.5l5.5-5.5M7 3.5H4A1.5 1.5 0 0 0 2.5 5v7A1.5 1.5 0 0 0 4 13.5h7a1.5 1.5 0 0 0 1.5-1.5V9"/></svg>"#;

// MARK: - 別ウインドウのプレビュー

#[derive(Debug, Clone, Copy)]
enum PreviewCmd {
    SetMode(PreviewMode),
    /// 編集の画面に戻す
    Attach,
    /// ウインドウが閉じられた
    Closed,
}

/// 別ウインドウ (別の VirtualDom) に渡すもの。signal はウインドウをまたげないので channel でつなぐ。
#[derive(Clone)]
struct PreviewLink {
    snap: watch::Receiver<PreviewSnapshot>,
    scroll: watch::Receiver<f64>,
    cmd: mpsc::UnboundedSender<PreviewCmd>,
}

/// 編集の画面の側: プレビューのウインドウを開き、中身を送り続ける。この部品が消えるとウインドウを閉じる。
#[component]
fn DetachedPreview() -> Element {
    let mut state = use_context::<AppState>();
    let (snap_tx, scroll_tx, cmd_rx, link) = use_hook(|| {
        let (snap_tx, snap_rx) = watch::channel(PreviewSnapshot::default());
        let (scroll_tx, scroll_rx) = watch::channel(0.0);
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let link = PreviewLink { snap: snap_rx, scroll: scroll_rx, cmd: cmd_tx };
        (Rc::new(snap_tx), Rc::new(scroll_tx), Rc::new(RefCell::new(Some(cmd_rx))), link)
    });
    let mut win = use_signal(|| None::<DesktopContext>);
    // 編集の画面のウインドウを閉じるときは、プレビューも閉じる (閉じた知らせで設定を変えない)
    let mut closing = use_signal(|| false);

    use_hook(move || {
        let dom = VirtualDom::new_with_props(PreviewWindow, link.clone());
        let window = WindowBuilder::new()
            .with_title("プレビュー — VEdit")
            .with_inner_size(LogicalSize::new(900.0, 920.0))
            .with_min_inner_size(LogicalSize::new(420.0, 360.0));
        let cfg = crate::webview_config(ROOTS.get().cloned().unwrap_or_default()).with_menu(None).with_window(window);
        let pending = dioxus::desktop::window().new_window(dom, cfg);
        spawn(async move {
            let ctx = pending.resolve().await;
            win.set(Some(ctx));
        });
    });

    use_drop(move || {
        if let Some(ctx) = win.peek().as_ref() {
            ctx.close();
        }
        document::eval("window.__veditScroll = null");
    });

    use_wry_event_handler(move |event, _| {
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
            closing.set(true);
            if let Some(ctx) = win.peek().as_ref() {
                ctx.close();
            }
        }
    });

    // 中身を送る
    {
        let snap_tx = snap_tx.clone();
        use_effect(move || {
            snap_tx.send_replace(preview_snapshot(state));
        });
    }

    // 本文の欄のスクロールを送る
    {
        let scroll_tx = scroll_tx.clone();
        use_future(move || {
            let scroll_tx = scroll_tx.clone();
            async move {
                let mut ev = document::eval("window.__veditScroll = (r) => dioxus.send(r); await new Promise(() => {});");
                while let Ok(r) = ev.recv::<f64>().await {
                    scroll_tx.send_replace(r);
                }
            }
        });
    }

    // ウインドウからの操作
    use_future(move || {
        let rx = cmd_rx.borrow_mut().take();
        async move {
            let Some(mut rx) = rx else { return };
            while let Some(cmd) = rx.recv().await {
                match cmd {
                    PreviewCmd::SetMode(m) => set_preview_mode(state, m),
                    PreviewCmd::Attach => toggle_preview_window(state),
                    PreviewCmd::Closed if !closing() => {
                        // 閉じたらプレビューを隠す (⌥⌘P でまた別ウインドウに出る)
                        state.settings.write().show_preview = false;
                        state.settings.peek().save();
                    }
                    PreviewCmd::Closed => {}
                }
            }
        }
    });

    rsx! {}
}

/// プレビューのウインドウの中身 (別の VirtualDom で動く)。
#[allow(non_snake_case)]
fn PreviewWindow(link: PreviewLink) -> Element {
    let mut snap = use_signal(|| link.snap.borrow().clone());
    {
        let rx = link.snap.clone();
        use_future(move || {
            let mut rx = rx.clone();
            async move {
                while rx.changed().await.is_ok() {
                    let s = rx.borrow_and_update().clone();
                    if *snap.peek() != s {
                        snap.set(s);
                    }
                }
            }
        });
    }
    {
        let rx = link.scroll.clone();
        use_future(move || {
            let mut rx = rx.clone();
            async move {
                loop {
                    let r = *rx.borrow_and_update();
                    document::eval(&format!("window.vedit && window.vedit.setQuickScroll({r})"));
                    if rx.changed().await.is_err() {
                        break;
                    }
                }
            }
        });
    }
    let cmd = link.cmd.clone();
    {
        let cmd = cmd.clone();
        use_wry_event_handler(move |event, _| {
            if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
                let _ = cmd.send(PreviewCmd::Closed);
            }
        });
    }
    use_effect(move || {
        let title = snap.read().title.clone();
        let t = if title.is_empty() { "プレビュー — VEdit".to_string() } else { format!("{title} — プレビュー") };
        dioxus::desktop::window().set_title(&t);
    });

    let (c1, c2) = (cmd.clone(), cmd);
    rsx! {
        div { class: "preview-window",
            PreviewBody {
                snap: snap(),
                detached: true,
                on_mode: move |m| { let _ = c1.send(PreviewCmd::SetMode(m)); },
                on_window: move |_| { let _ = c2.send(PreviewCmd::Attach); },
            }
        }
    }
}

// MARK: - 情報欄

#[component]
fn Inspector() -> Element {
    let mut state = use_context::<AppState>();
    let Some(doc) = state.doc.read().clone() else { return rsx! {} };
    let (cats, tags) = state.terms.read().clone();
    let open = state.open.read().clone();
    let repo = state.repo.read().clone();
    let live = state.live_url();
    let is_draft = open.as_ref().is_some_and(|o| o.is_draft());

    let mut edit = move |f: Box<dyn FnOnce(&mut PostDocument)>| {
        if let Some(d) = state.doc.write().as_mut() {
            f(d);
        }
    };

    let date_local = parse_date(&doc.date).map(|d| d.format("%Y-%m-%dT%H:%M").to_string()).unwrap_or_default();
    let offset = doc.date.get(19..).filter(|o| o.starts_with('+') || o.starts_with('-')).unwrap_or("+09:00").to_string();

    rsx! {
        aside { class: "inspector",
            h4 { "記事" }
            label { "タイトル"
                textarea {
                    class: "title-input",
                    rows: "2",
                    value: "{doc.title}",
                    oninput: move |e| edit(Box::new(move |d| d.title = e.value())),
                }
            }
            label { "スラッグ"
                input {
                    value: "{doc.slug}",
                    title: "URL の最後の部分。ファイル名は変わりません。",
                    oninput: move |e| edit(Box::new(move |d| d.slug = e.value())),
                }
            }
            if !slug_is_valid(&doc.slug) { p { class: "warn small", "スラッグに / や空白は使えません" } }
            div { class: "field-label", "状態" }
            if is_draft {
                if let Some(sch) = doc.schedule.clone() {
                    div { class: "schedule-box",
                        p { class: "small",
                            strong { "予約投稿" }
                            if sch.error.is_some() {
                                " {display_date_time(&sch.at)} に{sch.status.label()}する予定でした。"
                            } else {
                                " {display_date_time(&sch.at)} に{sch.status.label()}します。"
                            }
                        }
                        if let Some(err) = &sch.error {
                            p { class: "warn small", "予約の時刻に公開できませんでした: {err}" }
                            p { class: "muted small", "直してから「公開…」でもう一度予約してください。" }
                        } else {
                            p { class: "muted small", "時刻になると、下書きを記事にしてコミット → push → サーバーへ転送します。Mac がスリープ中なら、起きたときに公開します。" }
                        }
                        button { onclick: move |_| state.cancel_schedule(), "予約を取り消す" }
                    }
                } else {
                    p { class: "small status-hint", "ローカルの下書き。まだブログには入っていません。「公開…」を押すと記事になってサイトに出ます (日時を指定して予約もできます)。" }
                }
            } else {
                div { class: "segmented status-picker",
                    for st in Status::ALL {
                        button {
                            key: "{st:?}",
                            class: if doc.status() == st { "on" } else { "" },
                            title: "{st.hint()}",
                            onclick: move |_| edit(Box::new(move |d| d.set_status(st))),
                            "{st.label()}"
                        }
                    }
                }
                p { class: "muted small status-hint", "{doc.status().hint()}" }
            }

            h4 { "日時" }
            label { "公開日時"
                input {
                    r#type: "datetime-local",
                    value: "{date_local}",
                    onchange: move |e| {
                        let v = e.value();
                        let off = offset.clone();
                        if v.len() >= 16 {
                            edit(Box::new(move |d| {
                                d.date = format!("{}:00{off}", &v[..16]);
                                // 予約していれば、予約の時刻も合わせる
                                if let Some(s) = d.schedule.as_mut() {
                                    s.at = d.date.clone();
                                    s.error = None;
                                }
                            }));
                        }
                    },
                }
            }
            if doc.schedule.is_none() {
                button { onclick: move |_| edit(Box::new(|d| d.date = now_string())), "公開日時を今にする" }
            }
            if is_draft && doc.schedule.is_none() {
                p { class: "muted small", "変えなければ、公開したときの日時になります。" }
            }
            if let Some(u) = doc.updated.as_ref().filter(|u| !u.is_empty()) {
                p { class: "muted small", "更新日時: {display_date(u)}" }
            }
            if doc.wp_permalink().is_some() {
                p { class: "muted small", "WordPress から移した記事なので、URL は以前のまま変わりません。" }
            }

            h4 { "分類" }
            TokenInput {
                label: "カテゴリ",
                list_id: "cats",
                values: doc.categories.clone(),
                completions: cats,
                onchange: move |v: Vec<String>| edit(Box::new(move |d| d.categories = v)),
            }
            TokenInput {
                label: "タグ",
                list_id: "tags",
                values: doc.tags.clone(),
                completions: tags,
                onchange: move |v: Vec<String>| edit(Box::new(move |d| d.tags = v)),
            }

            h4 { "説明" }
            label { "検索結果・SNS 用 (空なら本文の冒頭)"
                textarea {
                    rows: "3",
                    value: "{doc.description.clone().unwrap_or_default()}",
                    oninput: move |e| {
                        let v = e.value();
                        edit(Box::new(move |d| d.description = if v.is_empty() { None } else { Some(v) }))
                    },
                }
            }

            if let (Some(open), Some(repo)) = (open, repo) {
                h4 { "ファイル" }
                p { class: "small mono selectable", "URL: {repo.site_path(&doc, open.kind)}" }
                p { class: "small mono selectable", "{source_name(&state, &open.source)}" }
                div { class: "buttons",
                    button { onclick: move |_| reveal(state), "Finder で表示" }
                    if let Some(url) = live {
                        button { onclick: move |_| open_url(&url), "サイトで開く" }
                    }
                }
                div { class: "danger-zone",
                    button { class: "danger", onclick: move |_| state.modal.set(Modal::Delete), if is_draft { "下書きを削除…" } else { "記事を削除…" } }
                }
            }
        }
    }
}

/// 保存先のファイル名。
fn source_name(state: &AppState, source: &Source) -> String {
    let path = match source {
        Source::File(path) => path.clone(),
        Source::Draft(id) => state.draft_store().path(id),
    };
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// カテゴリ・タグの入力。Return か読点で確定、× で外す。
#[component]
fn TokenInput(label: String, list_id: String, values: Vec<String>, completions: Vec<String>, onchange: EventHandler<Vec<String>>) -> Element {
    let mut draft = use_signal(String::new);
    let current = values.clone();
    let commit = {
        let current = current.clone();
        move |text: String| {
            let mut v = current.clone();
            for t in text.split([',', '、']).map(str::trim).filter(|t| !t.is_empty()) {
                if !v.iter().any(|x| x == t) {
                    v.push(t.to_string());
                }
            }
            if v != current {
                onchange.call(v);
            }
        }
    };
    let commit2 = commit.clone();
    let existing: HashSet<&String> = values.iter().collect();
    let options: Vec<String> = completions.iter().filter(|c| !existing.contains(c)).cloned().collect();

    rsx! {
        div { class: "tokens-field",
            span { class: "field-label", "{label}" }
            div { class: "tokens",
                for (i, t) in values.iter().enumerate() {
                    span { key: "{t}", class: "token",
                        "{t}"
                        button {
                            class: "token-x",
                            title: "外す",
                            onclick: {
                                let current = current.clone();
                                move |_| {
                                    let mut v = current.clone();
                                    v.remove(i);
                                    onchange.call(v);
                                }
                            },
                            "×"
                        }
                    }
                }
                input {
                    class: "token-input",
                    list: "{list_id}",
                    placeholder: "入力して Return",
                    value: "{draft}",
                    oninput: move |e| {
                        let v = e.value();
                        if v.ends_with(',') || v.ends_with('、') {
                            commit(v);
                            draft.set(String::new());
                        } else {
                            draft.set(v);
                        }
                    },
                    onkeydown: move |e| {
                        // 日本語入力の確定の Return では確定しない
                        if e.key() == Key::Enter && !e.is_composing() {
                            e.prevent_default();
                            commit2(draft());
                            draft.set(String::new());
                        }
                    },
                }
                datalist { id: "{list_id}",
                    for o in options { option { value: "{o}" } }
                }
            }
        }
    }
}

// MARK: - 新しい記事

#[component]
fn NewPostSheet() -> Element {
    let mut state = use_context::<AppState>();
    let mut kind = use_signal(|| match *state.view.peek() {
        ListView::Files(k) => k,
        ListView::Drafts => PostKind::Post,
    });
    let mut title = use_signal(String::new);
    let mut slug = use_signal(|| suggest_slug(""));
    let mut slug_edited = use_signal(|| false);
    let valid = !title.read().trim().is_empty() && slug_is_valid(&slug.read());
    let url = match kind() {
        PostKind::Post => format!("/年/月/日/{}/", slug()),
        PostKind::Page => format!("/{}/", slug()),
    };
    let mut create = move || {
        if valid && state.create_post(kind(), &title(), &slug()) {
            state.modal.set(Modal::None);
        }
    };

    rsx! {
        div { class: "overlay",
            div { class: "sheet",
                h2 { "新しい記事" }
                div { class: "segmented",
                    for k in PostKind::ALL {
                        button { class: if k == kind() { "on" } else { "" }, onclick: move |_| kind.set(k), "{k.label()}" }
                    }
                }
                label { "タイトル"
                    input {
                        autofocus: true,
                        value: "{title}",
                        oninput: move |e| {
                            title.set(e.value());
                            if !slug_edited() { slug.set(suggest_slug(&e.value())); }
                        },
                        onkeydown: move |e| if e.key() == Key::Enter && !e.is_composing() { create() },
                    }
                }
                label { "スラッグ"
                    input {
                        value: "{slug}",
                        oninput: move |e| { slug.set(e.value()); slug_edited.set(true); },
                    }
                }
                p { class: "muted small", "URL は {url} になります。この Mac の下書きとして作り、公開するまでブログのフォルダには入れません。" }
                div { class: "sheet-buttons",
                    button { onclick: move |_| state.modal.set(Modal::None), "キャンセル" }
                    button { class: "primary", disabled: !valid, onclick: move |_| create(), "作る" }
                }
            }
        }
    }
}

// MARK: - 削除

#[component]
fn DeleteSheet() -> Element {
    let mut state = use_context::<AppState>();
    let Some(doc) = state.doc.read().clone() else { return rsx! {} };
    let is_draft = state.open.read().as_ref().is_some_and(|o| o.is_draft());
    let file = state.open.read().as_ref().map(|o| source_name(&state, &o.source)).unwrap_or_default();
    let title = if doc.title.is_empty() { file.clone() } else { doc.title.clone() };
    let was_live = state.open.read().as_ref().is_some_and(|o| o.saved.status().is_live());
    rsx! {
        div { class: "overlay",
            div { class: "sheet",
                h2 { if is_draft { "下書きを削除" } else { "記事を削除" } }
                p { "「{title}」をゴミ箱に移します。" }
                p { class: "muted small mono", "{file}" }
                ul { class: "notes small",
                    li { "Finder のゴミ箱から「戻す」で元に戻せます。" }
                    if was_live {
                        li { "サイトに出ている記事です。次に「公開」すると、サイトからも消えます。" }
                    }
                    li { "本文の画像 (static/) は消しません。" }
                }
                if !is_draft {
                    p { class: "muted small", "サイトから外すだけなら、削除せずに状態を「非公開」にする方法もあります。" }
                }
                div { class: "sheet-buttons",
                    button { onclick: move |_| state.modal.set(Modal::None), "キャンセル" }
                    button {
                        class: "primary danger-fill",
                        onclick: move |_| {
                            state.modal.set(Modal::None);
                            state.delete_open();
                        },
                        "ゴミ箱に移す"
                    }
                }
            }
        }
    }
}

// MARK: - 公開

#[component]
fn PublishSheet() -> Element {
    let mut state = use_context::<AppState>();
    let Some(repo) = state.repo.read().clone() else { return rsx! {} };
    let open_status = state.doc.read().as_ref().map(|d| d.status());
    // 開いているローカルの下書きの題。公開すると記事になるので None に変わる
    let draft_title = state.open.read().as_ref().filter(|o| o.is_draft()).map(|o| o.saved.title.clone());
    let has_draft = draft_title.is_some();
    let mut include_draft = use_signal(|| true);
    let mut draft_status = use_signal(|| Status::Public);
    let title = state.doc.peek().as_ref().map(|d| d.title.clone()).unwrap_or_default();
    // 日時を指定して予約する (下書きだけ)
    let mut later = use_signal(|| false);
    let mut schedule_at = use_signal(|| suggest_schedule_input(&state.doc.peek().as_ref().map(|d| d.date.clone()).unwrap_or_default()));
    let scheduling = has_draft && include_draft() && later();
    let reserve = move |_| {
        let Some(at) = from_local_input(&schedule_at()) else {
            state.error.set(Some("予約の日時を入れてください。".into()));
            return;
        };
        if state.schedule_open_draft(&at, draft_status()) {
            state.modal.set(Modal::None);
        }
    };

    let p = use_hook(|| Publisher {
        changes: Signal::new(vec![]),
        selected: Signal::new(HashSet::new()),
        message: Signal::new(if title.is_empty() { "記事を更新".into() } else if has_draft { format!("記事「{title}」を公開") } else { format!("記事「{title}」を更新") }),
        commit: Signal::new(true),
        push: Signal::new(state.settings.peek().push_on_publish),
        deploy: Signal::new(true),
        branch: Signal::new(String::new()),
        log: Signal::new(vec![]),
        phase: Signal::new(Phase::Idle),
        task: Signal::new(None),
    });
    let root = repo.root.clone();
    use_hook({
        let root = root.clone();
        move || {
            spawn(p.refresh(root));
        }
    });

    let changes: Vec<Change> = p.changes.read().clone();
    let selected = p.selected.read().clone();
    let running = p.is_running();
    let branch = p.branch.read().clone();
    let n_selected = changes.iter().filter(|c| selected.contains(&c.path)).count();

    let deploy_command = state.deploy_command();
    let dry_run_command = state.dry_run_command();
    // 本番へ出す前に、何をするかをシートの中で見せて確かめる
    let mut confirm = use_signal(|| None::<String>);
    let root_ask = root.clone();
    let ask = move |_| {
        let mut parts = vec![];
        let mut n_files = n_selected;
        if has_draft && include_draft() {
            if !state.can_publish_draft(draft_status()) {
                return;
            }
            parts.push(format!("下書きを記事にする ({})", draft_status().label()));
            n_files += 1;
        }
        if *p.commit.peek() && n_files > 0 {
            if shell::thumbnail_command(&root_ask).is_some() {
                parts.push("サムネイルを作る".into());
            }
            parts.push(format!("{n_files} 個のファイルをコミット"));
        }
        if *p.push.peek() {
            parts.push(format!("{} を push", p.branch.peek()));
        }
        if *p.deploy.peek() {
            parts.push("サーバーへ転送".into());
        }
        confirm.set(Some(parts.join(" → ")));
    };
    let root_run = root.clone();
    let run = move |_| {
        confirm.set(None);
        let mut paths: Vec<String> = p.changes.peek().iter().map(|c| c.path.clone()).filter(|c| p.selected.peek().contains(c)).collect();
        if has_draft && include_draft() {
            // ここで初めてブログのフォルダに書き出す
            let Some(path) = state.publish_open_draft(draft_status()) else { return };
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        let steps = shell::publish_steps(
            &paths,
            &p.message.peek(),
            *p.commit.peek(),
            *p.push.peek(),
            shell::thumbnail_command(&root_run),
            p.deploy.peek().then_some(deploy_command.as_str()),
        );
        // サムネイルを作ると記事の前付けが書き換わるので、終わったら開いている記事を読み直す
        // (読み直さないと、次の自動保存で古い前付けを書き戻してしまう)
        p.run_steps(root_run.clone(), steps, move || state.refresh_from_disk());
    };
    let root_dry = root.clone();
    let dry = move |_| {
        p.run_steps(root_dry.clone(), vec![shell::Step { title: "転送内容を確認しています".into(), command: dry_run_command.clone() }], || {})
    };

    let log = p.log.read().clone();
    let phase = p.phase.read().clone();
    let mut message = p.message;
    let (mut commit, mut push, mut deploy) = (p.commit, p.push, p.deploy);
    let mut sel = p.selected;
    let nothing = !(commit() || push() || deploy());

    rsx! {
        div { class: "overlay",
            div { class: "sheet wide",
                h2 { "サイトに公開" }
                if let Some(title) = &draft_title {
                    fieldset {
                        legend { "ローカルの下書き" }
                        label { class: "check",
                            input { r#type: "checkbox", checked: include_draft(), disabled: running, onchange: move |e| { include_draft.set(e.checked()); confirm.set(None); } }
                            span { "「{title}」を公開する" }
                        }
                        if include_draft() {
                            div { class: "segmented status-picker",
                                for st in [Status::Public, Status::Unlisted] {
                                    button {
                                        key: "{st:?}",
                                        class: if draft_status() == st { "on" } else { "" },
                                        onclick: move |_| { draft_status.set(st); confirm.set(None); },
                                        "{st.label()}"
                                    }
                                }
                            }
                            p { class: "muted small status-hint", "{draft_status().hint()}" }
                            div { class: "segmented status-picker",
                                button { class: if !later() { "on" } else { "" }, disabled: running, onclick: move |_| { later.set(false); confirm.set(None); }, "今すぐ公開" }
                                button { class: if later() { "on" } else { "" }, disabled: running, onclick: move |_| { later.set(true); confirm.set(None); }, "日時を指定して予約" }
                            }
                            if later() {
                                label { "公開する日時"
                                    input { r#type: "datetime-local", value: "{schedule_at}", oninput: move |e| schedule_at.set(e.value()) }
                                }
                                p { class: "muted small",
                                    "その時刻になると、下書きを記事にしてコミット → "
                                    if state.settings.read().push_on_publish { "push → " }
                                    "サーバーへ転送 ({deploy_command_label(&state)}) します。記事の公開日時も予約の日時になります。"
                                }
                                p { class: "muted small",
                                    if state.settings.read().scheduled_in_background {
                                        "VEdit を閉じていても公開します。Mac がスリープ中なら、起きたときに公開します。"
                                    } else {
                                        "VEdit を開いているあいだに公開します (設定でアプリを閉じていても公開するようにできます)。"
                                    }
                                }
                            }
                        }
                    }
                }
                match open_status.filter(|_| !has_draft) {
                    Some(Status::Draft) => rsx! { p { class: "warn", "⚠︎ 開いている記事は下書きです。サイトには出ません。公開するには、情報欄で状態を「公開」か「限定公開」にしてください。" } },
                    Some(Status::Private) => rsx! { p { class: "warn", "⚠︎ 開いている記事は非公開です。サイトには出ません (公開済みなら、この公開でサイトから消えます)。" } },
                    Some(Status::Unlisted) => rsx! { p { class: "muted", "開いている記事は限定公開です。URL を知っている人だけが読めて、一覧・フィード・検索には載りません。" } },
                    _ => rsx! {},
                }
                if scheduling {
                div { class: "sheet-buttons",
                    div { class: "status" }
                    button { onclick: move |_| state.modal.set(Modal::None), "閉じる" }
                    button { class: "primary", onclick: reserve, "予約する" }
                }
                } else {
                fieldset {
                    legend { "変更したファイル (content/ と static/)" }
                    if changes.is_empty() {
                        p { class: "muted", "コミットしていない変更はありません。" }
                    } else {
                        ul { class: "changes",
                            for c in changes {
                                li { key: "{c.path}",
                                    label { class: "check",
                                        input {
                                            r#type: "checkbox",
                                            checked: selected.contains(&c.path),
                                            onchange: {
                                                let path = c.path.clone();
                                                move |e: FormEvent| {
                                                    if e.checked() { sel.write().insert(path.clone()); } else { sel.write().remove(&path); }
                                                }
                                            },
                                        }
                                        span { class: "change-label", "{c.label()}" }
                                        span { class: "mono", "{c.path}" }
                                    }
                                }
                            }
                        }
                    }
                }
                label { class: "check",
                    input { r#type: "checkbox", checked: commit(), onchange: move |e| commit.set(e.checked()) }
                    "選んだファイルを Git にコミットする"
                }
                input { class: "indent", disabled: !commit(), value: "{message}", oninput: move |e| message.set(e.value()) }
                label { class: "check",
                    input { r#type: "checkbox", checked: push(), onchange: move |e| push.set(e.checked()) }
                    "GitHub に push する (ブランチ: {branch})"
                }
                label { class: "check",
                    input { r#type: "checkbox", checked: deploy(), onchange: move |e| deploy.set(e.checked()) }
                    "サーバーへ転送する ({deploy_command_label(&state)})"
                }
                LogView { lines: log }
                if let Some(summary) = confirm() {
                    div { class: "confirm",
                        div { class: "grow",
                            strong { "本番のサイトに公開しますか?" }
                            div { class: "small", "{summary}" }
                        }
                        button { onclick: move |_| confirm.set(None), "やめる" }
                        button { class: "primary", onclick: run, "公開する" }
                    }
                } else {
                div { class: "sheet-buttons",
                    div { class: "status",
                        match phase {
                            Phase::Idle => rsx! {},
                            Phase::Running(s) => rsx! { span { class: "spinner" } " {s}" },
                            Phase::Succeeded => rsx! { span { class: "ok", "✓ 完了しました" } },
                            Phase::Failed(s) => rsx! { span { class: "warn", "✗ {s}" } },
                        }
                    }
                    button { disabled: running, title: "何が転送・削除されるかを見ます", onclick: dry, "転送内容を確認" }
                    if running {
                        button { onclick: move |_| p.cancel(), "中止" }
                    } else {
                        button { onclick: move |_| state.modal.set(Modal::None), "閉じる" }
                    }
                    button { class: "primary", disabled: running || nothing, onclick: ask, "公開する…" }
                }
                }
                }
            }
        }
    }
}

fn deploy_command_label(state: &AppState) -> String {
    state.deploy_command()
}

#[component]
fn LogView(lines: Vec<String>) -> Element {
    // 最後の行が見えるようにする
    let n = lines.len();
    use_effect(use_reactive!(|n| {
        let _ = n;
        document::eval("const l = document.getElementById('log'); if (l) l.scrollTop = l.scrollHeight;");
    }));
    rsx! {
        pre { id: "log", class: "log",
            for (i, l) in lines.iter().enumerate() { div { key: "{i}", "{l}" } }
        }
    }
}

// MARK: - 設定

/// 長いパスを Finder での呼び方に近い形にする。
fn short_path(p: &std::path::Path) -> String {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    if let Ok(rest) = p.strip_prefix(home.join("Library/Mobile Documents/com~apple~CloudDocs")) {
        return format!("iCloud Drive/{}", rest.display());
    }
    if p.starts_with(crate::state::support_dir()) {
        return "この Mac の中".into();
    }
    p.strip_prefix(&home).map_or_else(|_| p.display().to_string(), |r| format!("~/{}", r.display()))
}

#[component]
fn SettingsSheet() -> Element {
    let mut state = use_context::<AppState>();
    let s = state.settings.read().clone();
    let repo_path = state.repo.read().as_ref().map(|r| r.root.display().to_string()).unwrap_or("未設定".into());
    let drafts_dir = state.draft_store().dir;
    let drafts_path = short_path(&drafts_dir);
    let mut update = move |f: Box<dyn FnOnce(&mut crate::state::Settings)>| {
        f(&mut state.settings.write());
        state.settings.peek().save();
    };
    rsx! {
        div { class: "overlay",
            div { class: "sheet",
                h2 { "設定" }
                label { "ブログのフォルダ"
                    div { class: "row",
                        span { class: "mono small grow", "{repo_path}" }
                        button { onclick: move |_| state.choose_repo(), "変更…" }
                    }
                }
                label { "ローカル下書きのフォルダ"
                    div { class: "row",
                        span { class: "mono small grow", title: "{drafts_dir.display()}", "{drafts_path}" }
                        if s.drafts_dir.is_some() {
                            button { onclick: move |_| state.set_drafts_dir(None), "この Mac の中に戻す" }
                        }
                        button { onclick: move |_| state.choose_drafts_dir(), "変更…" }
                    }
                }
                p { class: "muted small",
                    if s.drafts_dir.is_some() {
                        "フォルダを変えても、今の下書きはこのフォルダに残ります (ほかの端末から消さないため)。"
                    } else {
                        "iCloud Drive のフォルダにすると、ほかの端末と共有できます。今の下書きは新しいフォルダへ移します。"
                    }
                }
                label { "転送のコマンド"
                    input { value: "{s.deploy_command}", oninput: move |e| update(Box::new(move |s| s.deploy_command = e.value())) }
                }
                label { "転送内容の確認のコマンド"
                    input { value: "{s.dry_run_command}", oninput: move |e| update(Box::new(move |s| s.dry_run_command = e.value())) }
                }
                label { class: "check",
                    input { r#type: "checkbox", checked: s.push_on_publish, onchange: move |e| update(Box::new(move |s| s.push_on_publish = e.checked())) }
                    "公開するときに GitHub へ push する"
                }
                label { class: "check",
                    input { r#type: "checkbox", checked: s.pull_on_start, onchange: move |e| update(Box::new(move |s| s.pull_on_start = e.checked())) }
                    "起動したときに GitHub から取り込む (git pull)"
                }
                label { class: "check",
                    input {
                        r#type: "checkbox",
                        checked: s.scheduled_in_background,
                        onchange: move |e| {
                            update(Box::new(move |s| s.scheduled_in_background = e.checked()));
                            state.sync_agent();
                        },
                    }
                    "アプリを閉じていても予約投稿を公開する"
                }
                p { class: "muted small", "予約した下書きがあるあいだ、1 分ごとに確かめます (ログイン中で Mac が起きているとき)。オフにすると、VEdit を開いているときだけ公開します。" }
                p { class: "muted small", "コマンドはブログのフォルダで、ログインシェル (zsh -l) から実行します。" }
                div { class: "sheet-buttons",
                    button { class: "primary", onclick: move |_| state.modal.set(Modal::None), "閉じる" }
                }
            }
        }
    }
}

/// 標準の base64 だけを読む小さなデコーダ (画像の受け渡し用)。
mod base64_lite {
    pub fn decode(s: &str) -> Option<Vec<u8>> {
        fn val(c: u8) -> Option<u32> {
            Some(match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            } as u32)
        }
        let bytes: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace() && *b != b'=').collect();
        let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
        for chunk in bytes.chunks(4) {
            let mut n = 0u32;
            for (i, &c) in chunk.iter().enumerate() {
                n |= val(c)? << (18 - 6 * i);
            }
            out.push((n >> 16) as u8);
            if chunk.len() > 2 {
                out.push((n >> 8) as u8);
            }
            if chunk.len() > 3 {
                out.push(n as u8);
            }
        }
        Some(out)
    }
}
