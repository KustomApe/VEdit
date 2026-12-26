// 本文の欄の補助: カーソル位置への挿入、⌘B/⌘I/⌘K、画像の貼り付け・ドロップ、簡易プレビューのスクロール合わせ。
(() => {
  if (window.vedit) return;
  const editor = () => document.getElementById('editor');
  const changed = (t) => t.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText' }));

  window.vedit = {
    insert(text) {
      const t = editor();
      if (!t) return;
      t.focus();
      t.setRangeText(text, t.selectionStart, t.selectionEnd, 'end');
      changed(t);
    },
    wrap(pre, post, selectInner) {
      const t = editor();
      const [s, e] = [t.selectionStart, t.selectionEnd];
      const inner = t.value.slice(s, e);
      t.setRangeText(pre + inner + post, s, e, 'select');
      if (selectInner) t.setSelectionRange(s + pre.length, s + pre.length + inner.length);
      changed(t);
    },
    quickHtml: '',
    quickScroll: 0,
    postQuick() {
      const f = document.getElementById('quick');
      if (f && f.contentWindow) f.contentWindow.postMessage({ html: this.quickHtml, scroll: this.quickScroll }, '*');
    },
    setQuick(html) { this.quickHtml = html; this.postQuick(); },
  };

  // 簡易プレビューが読み込まれたら中身を送る
  addEventListener('message', (e) => { if (e.data && e.data.quickReady) window.vedit.postQuick(); });

  document.addEventListener('keydown', (e) => {
    const t = e.target;
    if (!t || t.id !== 'editor' || !e.metaKey || e.shiftKey || e.altKey || e.ctrlKey) return;
    if (e.key === 'b') { e.preventDefault(); window.vedit.wrap('**', '**', true); }
    else if (e.key === 'i') { e.preventDefault(); window.vedit.wrap('*', '*', true); }
    else if (e.key === 'k') {
      e.preventDefault();
      const [s, end] = [t.selectionStart, t.selectionEnd];
      const label = t.value.slice(s, end);
      t.setRangeText(`[${label}](https://)`, s, end, 'end');
      const urlStart = s + label.length + 3;
      t.setSelectionRange(urlStart, urlStart + 8);
      changed(t);
    }
  }, true);

  document.addEventListener('scroll', (e) => {
    const t = e.target;
    if (!t || t.id !== 'editor') return;
    const max = t.scrollHeight - t.clientHeight;
    window.vedit.quickScroll = max > 0 ? t.scrollTop / max : 0;
    const f = document.getElementById('quick');
    if (f && f.contentWindow) f.contentWindow.postMessage({ scroll: window.vedit.quickScroll }, '*');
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
