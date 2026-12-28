// 本文の欄の補助: カーソル位置への挿入、書式のボタンと ⌘B/⌘I/⌘K、画像の貼り付け・ドロップ、簡易プレビューのスクロール合わせ。
(() => {
  if (window.vedit) return;
  const editor = () => document.getElementById('editor');
  const changed = (t) => t.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText' }));

  // s〜e を text に置き換える。execCommand なら ⌘Z で戻せる (input イベントも出る)。
  const replace = (t, s, e, text) => {
    t.focus();
    t.setSelectionRange(s, e);
    const ok = text === '' ? document.execCommand('delete') : document.execCommand('insertText', false, text);
    if (!ok) {
      t.setRangeText(text, s, e, 'end');
      changed(t);
    }
  };

  // 選んだ範囲を含む行の全体 [始め, 終わり)
  const lineRange = (t) => {
    const v = t.value;
    const s = v.lastIndexOf('\n', t.selectionStart - 1) + 1;
    let e = t.selectionEnd;
    if (e > s && v[e - 1] === '\n') e--; // 次の行の頭まで選んだときは、その行を含めない
    const nl = v.indexOf('\n', e);
    return [s, nl < 0 ? v.length : nl];
  };

  // 囲む書式 (太字など)。もう囲まれていれば外す。
  const wrap = (pre, post, placeholder) => {
    const t = editor();
    if (!t) return;
    const v = t.value;
    const [s, e] = [t.selectionStart, t.selectionEnd];
    const inner = v.slice(s, e);
    if (v.slice(s - pre.length, s) === pre && v.slice(e, e + post.length) === post) {
      replace(t, s - pre.length, e + post.length, inner);
      t.setSelectionRange(s - pre.length, e - pre.length);
      return;
    }
    if (inner.startsWith(pre) && inner.endsWith(post) && inner.length >= pre.length + post.length) {
      const bare = inner.slice(pre.length, inner.length - post.length);
      replace(t, s, e, bare);
      t.setSelectionRange(s, s + bare.length);
      return;
    }
    const body = inner || placeholder || '';
    replace(t, s, e, pre + body + post);
    t.setSelectionRange(s + pre.length, s + pre.length + body.length);
  };

  // 行の頭に付ける書式 (見出し・箇条書きなど)。選んだ行の全部が持っていれば外す。
  const prefixLines = (make, strip) => {
    const t = editor();
    if (!t) return;
    const [s, e] = lineRange(t);
    const lines = t.value.slice(s, e).split('\n');
    const all = lines.some((l) => l.trim() !== '') && lines.every((l, i) => l.trim() === '' || l.startsWith(make(i)));
    const out = lines.map((l, i) => {
      if (all) return l.startsWith(make(i)) ? l.slice(make(i).length) : l;
      if (l.trim() === '' && lines.length > 1) return l;
      return make(i) + l.replace(strip, '');
    });
    const text = out.join('\n');
    replace(t, s, e, text);
    if (lines.length === 1) {
      const caret = s + text.length;
      t.setSelectionRange(caret, caret);
    } else {
      t.setSelectionRange(s, s + text.length);
    }
  };
  const HEADING = /^#{1,6}\s+/;
  const LIST = /^(\s*)([-*+]\s+\[[ xX]\]\s+|[-*+]\s+|\d+[.)]\s+)/;

  // 前後を空行で離して、ひとかたまりを入れる (区切り線・表・コードブロック)
  const insertBlock = (block, selectFrom, selectLen) => {
    const t = editor();
    if (!t) return;
    const v = t.value;
    const [s, e] = [t.selectionStart, t.selectionEnd];
    const before = v.slice(0, s);
    const lead = s === 0 ? '' : before.endsWith('\n\n') ? '' : before.endsWith('\n') ? '\n' : '\n\n';
    const after = v.slice(e);
    const trail = after.startsWith('\n\n') ? '' : after.startsWith('\n') ? '\n' : '\n\n';
    replace(t, s, e, lead + block + trail);
    const start = s + lead.length + (selectFrom ?? block.length);
    t.setSelectionRange(start, start + (selectLen ?? 0));
  };

  const link = () => {
    const t = editor();
    if (!t) return;
    const [s, e] = [t.selectionStart, t.selectionEnd];
    const label = t.value.slice(s, e);
    if (/^https?:\/\/\S+$/.test(label)) {
      replace(t, s, e, `[](${label})`);
      t.setSelectionRange(s + 1, s + 1);
      return;
    }
    replace(t, s, e, `[${label}](https://)`);
    const urlStart = s + label.length + 3;
    t.setSelectionRange(urlStart, urlStart + 8);
  };

  const codeBlock = () => {
    const t = editor();
    if (!t) return;
    const inner = t.value.slice(t.selectionStart, t.selectionEnd);
    insertBlock('```\n' + (inner || '') + '\n```', 4, inner.length);
  };

  // 画像のファイルを選ぶ。選んだものは貼り付け・ドロップと同じく static/ に保存される。
  const pickImage = () => {
    const input = document.createElement('input');
    input.type = 'file';
    input.accept = 'image/*';
    input.multiple = true;
    input.onchange = () => {
      const t = editor();
      if (t) t.focus();
      sendImages(input.files, { preventDefault() {} });
    };
    input.click();
  };

  const actions = {
    h2: () => prefixLines(() => '## ', HEADING),
    h3: () => prefixLines(() => '### ', HEADING),
    bold: () => wrap('**', '**', '太字'),
    italic: () => wrap('*', '*', '斜体'),
    strike: () => wrap('~~', '~~', '打ち消し'),
    code: () => wrap('`', '`', 'code'),
    link,
    image: pickImage,
    ul: () => prefixLines(() => '- ', LIST),
    ol: () => prefixLines((i) => `${i + 1}. `, LIST),
    task: () => prefixLines(() => '- [ ] ', LIST),
    quote: () => prefixLines(() => '> ', /^>\s?/),
    codeblock: codeBlock,
    table: () => insertBlock('| 見出し | 見出し |\n| --- | --- |\n| 内容 | 内容 |', 2, 3),
    hr: () => insertBlock('---'),
  };

  window.vedit = {
    insert(text) {
      const t = editor();
      if (!t) return;
      replace(t, t.selectionStart, t.selectionEnd, text);
    },
    wrap(pre, post) { wrap(pre, post); },
    format(name) { const f = actions[name]; if (f) f(); },
    quickHtml: '',
    quickScroll: 0,
    postQuick() {
      const f = document.getElementById('quick');
      if (f && f.contentWindow) f.contentWindow.postMessage({ html: this.quickHtml, scroll: this.quickScroll }, '*');
    },
    setQuick(html) { this.quickHtml = html; this.postQuick(); },
    // 別ウインドウのプレビューに、本文の欄のスクロール位置 (0〜1) を合わせる
    setQuickScroll(r) {
      this.quickScroll = r;
      const f = document.getElementById('quick');
      if (f && f.contentWindow) f.contentWindow.postMessage({ scroll: r }, '*');
    },
  };

  // 簡易プレビューが読み込まれたら中身を送る
  addEventListener('message', (e) => { if (e.data && e.data.quickReady) window.vedit.postQuick(); });

  document.addEventListener('keydown', (e) => {
    const t = e.target;
    if (!t || t.id !== 'editor' || !e.metaKey || e.shiftKey || e.altKey || e.ctrlKey) return;
    const name = { b: 'bold', i: 'italic', k: 'link' }[e.key];
    if (name) { e.preventDefault(); actions[name](); }
  }, true);

  // 書式のボタン (data-md)。押しても本文の欄からカーソルが離れないよう、mousedown で止める。
  document.addEventListener('mousedown', (e) => {
    if (e.target.closest && e.target.closest('[data-md]')) e.preventDefault();
  }, true);
  document.addEventListener('click', (e) => {
    const b = e.target.closest && e.target.closest('[data-md]');
    if (!b) return;
    e.preventDefault();
    const t = editor();
    if (t && document.activeElement !== t) t.focus();
    actions[b.dataset.md] && actions[b.dataset.md]();
  }, true);

  document.addEventListener('scroll', (e) => {
    const t = e.target;
    if (!t || t.id !== 'editor') return;
    const max = t.scrollHeight - t.clientHeight;
    window.vedit.setQuickScroll(max > 0 ? t.scrollTop / max : 0);
    // プレビューが別ウインドウにあるときは Rust に渡して、そちらに送ってもらう
    if (window.__veditScroll) window.__veditScroll(window.vedit.quickScroll);
  }, true);

  // 画像は Rust に送って static/ に保存してもらい、返ってきた Markdown を挿入する
  const sendImages = (files, e) => {
    const images = [...files].filter((f) => f.type.startsWith('image/'));
    if (!images.length) return false;
    e.preventDefault();
    for (const f of images) {
      const r = new FileReader();
      r.onload = () => {
        const data = String(r.result).split(',')[1] || '';
        const ext = (f.type.split('/')[1] || 'png').replace('jpeg', 'jpg').replace('svg+xml', 'svg');
        const name = f.name && f.name !== 'image.png' ? f.name : `image-${Date.now()}.${ext}`;
        window.__veditSend && window.__veditSend({ name, data });
      };
      r.readAsDataURL(f);
    }
    return true;
  };
  document.addEventListener('paste', (e) => {
    if (!e.target || e.target.id !== 'editor' || !e.clipboardData) return;
    sendImages(e.clipboardData.files, e);
  }, true);
  document.addEventListener('dragover', (e) => {
    if (e.target && e.target.id === 'editor') e.preventDefault();
  }, true);
  document.addEventListener('drop', (e) => {
    const t = e.target;
    if (!t || t.id !== 'editor' || !e.dataTransfer) return;
    // ドロップした位置にカーソルを置いてから挿入する
    if (document.caretRangeFromPoint) t.focus();
    sendImages(e.dataTransfer.files, e);
  }, true);
})();
