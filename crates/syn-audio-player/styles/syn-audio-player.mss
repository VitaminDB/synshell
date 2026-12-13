.grow { flex-grow: 1; }
.grow-clip { flex-grow: 1; min-width: 0px; overflow: hidden; }
.root { background-color: var(--bg); }
Text { color: var(--fg); font-size: 14px; }

.window-frame {
    border-radius: var(--window-radius);
    border: 1px solid var(--border);
    background-color: var(--bg);
}
.window-frame.flat { border-radius: 0px; border-width: 0px; }
.window-frame:window-maximized, .window-frame:window-fullscreen { border-radius: 0px; border-width: 0px; }

.drag { min-width: 40px; }
.drag-space { flex-grow: 1; min-height: 44px; align-items: center; }
.window-controls { padding: 0px 0px 0px 6px; align-items: center; }
SystemWindowControls { color: var(--fg); background-color: var(--hover); }

.sidebar {
    width: 248px;
    padding: 14px 12px;
    background-color: var(--surface);
    border-right-width: 1px;
    border-color: var(--border);
}

.brand { padding: 4px 6px 10px 6px; }
.brand-badge {
    width: 38px;
    height: 38px;
    border-radius: 11px;
    background-color: var(--accent);
}
.brand-icon { font-size: 22px; color: var(--accent-fg); }
.brand-title { font-size: 17px; font-weight: 700; color: var(--fg); }
.brand-sub { font-size: 11px; color: var(--muted); }

.divider {
    height: 1px;
    background-color: var(--border);
    margin: 4px 0px;
}

.section-title {
    font-size: 11px;
    font-weight: 700;
    color: var(--muted);
    letter-spacing: 0.9px;
}
.dnd-hint { font-size: 11px; color: var(--muted); padding: 0px 4px; }

.nav-item {
    padding: 8px 10px;
    border-radius: 10px;
    background-color: transparent;
    border: 1px solid transparent;
    transition: background-color 120ms ease-out, border-color 120ms ease-out;
}
.nav-item:hover { background-color: var(--hover); }
.nav-item.active {
    background-color: var(--accent-soft);
    border-color: var(--accent);
}
.nav-item.drop-hover {
    background-color: var(--accent-soft);
    border-color: var(--accent);
}
.nav-icon { font-size: 20px; color: var(--muted); }
.nav-icon.active { color: var(--accent); }
.nav-label { font-size: 13px; font-weight: 500; color: var(--fg); }
.nav-label.active { color: var(--accent); font-weight: 600; }
.nav-badge {
    font-size: 11px;
    font-weight: 600;
    color: var(--muted);
    padding: 2px 7px;
    border-radius: 99px;
    background-color: var(--hover);
}
.nav-badge.active {
    color: var(--accent-fg);
    background-color: var(--accent);
}

.pl-add-box {
    padding: 4px 2px;
}

.main-pane { background-color: var(--bg); }
.main-content { background-color: var(--bg); }

.topbar {
    padding: 6px 12px 6px 18px;
    border-bottom-width: 1px;
    border-color: var(--border);
    background-color: var(--bg);
}
.top-title { font-size: 17px; font-weight: 700; color: var(--fg); }
.now-title { font-size: 15px; font-weight: 600; color: var(--muted); }

.job-pill {
    padding: 4px 10px;
    border-radius: 99px;
    background-color: var(--accent-soft);
    border: 1px solid var(--accent);
    max-width: 340px;
    overflow: hidden;
}
.job-pill-icon { font-size: 16px; color: var(--accent); }
.job-pill-text { font-size: 12px; font-weight: 600; color: var(--accent); }

.ib {
    width: 38px;
    height: 38px;
    border-radius: 10px;
    transition: background-color 120ms ease-out;
}
.ib:hover { background-color: var(--hover); }
.ib:active { background-color: var(--pressed); }
.ib-icon { font-size: 21px; color: var(--fg); }

.ib-sm {
    width: 32px;
    height: 32px;
    border-radius: 8px;
    transition: background-color 120ms ease-out;
}
.ib-sm:hover { background-color: var(--hover); }
.ib-sm:active { background-color: var(--pressed); }
.ib-sm-icon { font-size: 18px; color: var(--fg); }
.ib-sm-icon.dim { color: var(--muted); }
.ib-sm-icon.active { color: var(--accent); }

.toolbar {
    padding: 12px 18px;
    border-bottom-width: 1px;
    border-color: var(--border);
    background-color: var(--bg);
}
.search-wrap { min-width: 220px; }
.search-icon { font-size: 18px; color: var(--muted); }

.cats-bar {
    padding: 8px 18px;
    border-bottom-width: 1px;
    border-color: var(--border);
}

.chip {
    padding: 6px 12px;
    border-radius: 99px;
    background-color: var(--surface);
    border: 1px solid var(--border);
    transition: background-color 120ms ease-out, border-color 120ms ease-out;
}
.chip:hover { background-color: var(--hover); }
.chip.active {
    background-color: var(--accent);
    border-color: var(--accent);
}
.chip-text { font-size: 12px; font-weight: 500; color: var(--fg); }
.chip-text.active { color: var(--accent-fg); font-weight: 600; }

.track-list { padding: 10px 14px 18px 14px; }
.track-row {
    padding: 8px 12px;
    border-radius: 11px;
    border: 1px solid transparent;
    background-color: transparent;
    transition: background-color 110ms ease-out, border-color 110ms ease-out;
}
.track-row:hover {
    background-color: var(--surface);
    border-color: var(--border);
}
.track-row.active {
    background-color: var(--accent-soft);
    border-color: var(--accent);
}

.drag-handle { font-size: 16px; color: var(--muted); }
.row-icon-box {
    width: 38px;
    height: 38px;
    border-radius: 9px;
    background-color: var(--surface);
    border: 1px solid var(--border);
}
.row-icon-box.active {
    background-color: var(--accent);
    border-color: var(--accent);
}
.row-icon { font-size: 20px; color: var(--muted); }
.row-icon.active { color: var(--accent-fg); }

.row-title { font-size: 14px; font-weight: 500; color: var(--fg); }
.row-title.active { color: var(--accent); font-weight: 700; }
.row-sub { font-size: 12px; color: var(--muted); }
.row-dur { font-size: 12px; color: var(--muted); min-width: 40px; text-align: right; }

.pill-ai {
    padding: 1px 6px;
    border-radius: 99px;
    background-color: var(--accent-soft);
}
.pill-ai-text { font-size: 10px; font-weight: 700; color: var(--accent); }

.pill-genre {
    padding: 1px 7px;
    border-radius: 99px;
    background-color: var(--surface);
    border: 1px solid var(--border);
}
.pill-genre-text { font-size: 11px; color: var(--muted); }

.pill-ok {
    padding: 2px 8px;
    border-radius: 99px;
    background-color: var(--ok-soft);
}
.pill-ok-text { font-size: 11px; font-weight: 600; color: var(--ok); }

.pl-header {
    padding: 18px 20px;
    border-bottom-width: 1px;
    border-color: var(--border);
    background-color: var(--surface);
}
.pl-hero-icon {
    width: 56px;
    height: 56px;
    border-radius: 14px;
    background-color: var(--accent);
}
.pl-hero-glyph { font-size: 30px; color: var(--accent-fg); }
.pl-title { font-size: 20px; font-weight: 700; color: var(--fg); }
.pl-idx { font-size: 12px; font-weight: 600; color: var(--muted); min-width: 22px; text-align: center; }

.drop-zone {
    margin: 16px;
    border-radius: 16px;
    border: 2px solid var(--border);
    background-color: var(--surface);
}

.empty { flex-grow: 1; padding: 36px; }
.empty-icon { font-size: 56px; color: var(--muted); }
.empty-text { color: var(--muted); text-align: center; font-size: 14px; }

.error-bar {
    margin: 8px 16px 0px 16px;
    padding: 8px 12px;
    border-radius: 10px;
    background-color: var(--danger);
}
.error-text { color: #ffffff; font-size: 13px; }

.ai-shell {
    flex-grow: 1;
    border: 2px solid transparent;
}
.ai-shell.drop-hover {
    border-color: var(--accent);
    background-color: var(--accent-soft);
}
.ai-header {
    padding: 10px 18px;
    border-bottom-width: 1px;
    border-color: var(--border);
    background-color: var(--surface);
}
.model-strip {
    padding: 4px 10px;
    border-radius: 8px;
    background-color: var(--bg);
    border: 1px solid var(--border);
}
.model-chip { font-size: 11px; color: var(--muted); font-weight: 600; }

.radio-pill {
    padding: 4px 10px;
    border-radius: 99px;
    background-color: var(--ok-soft);
    border: 1px solid var(--ok);
}
.radio-icon { font-size: 16px; color: var(--ok); }
.radio-text { font-size: 12px; font-weight: 600; color: var(--ok); }

.chat-scroll-wrap { min-height: 0px; }
.chat-list { padding: 20px 26px; }
.chat-row { width: 100%; }
.ai-avatar {
    width: 34px;
    height: 34px;
    border-radius: 17px;
    background-color: var(--accent-soft);
    border: 1px solid var(--accent);
}
.ai-avatar-icon { font-size: 18px; color: var(--accent); }
.bubble-author {
    font-size: 11px;
    font-weight: 700;
    color: var(--accent);
    letter-spacing: 0.4px;
}
.chat-bubble {
    padding: 13px 16px;
    border-radius: 4px 18px 18px 18px;
    border: 1px solid var(--border);
    background-color: var(--surface);
    max-width: 720px;
    overflow: hidden;
}
.chat-bubble.user {
    padding: 11px 16px;
    border-radius: 18px 18px 4px 18px;
    background-color: var(--accent);
    border-color: var(--accent);
    max-width: 620px;
    overflow: hidden;
}
.chat-text { font-size: 14px; color: var(--fg); }
.chat-text.user { color: var(--accent-fg); font-weight: 500; }
.chat-attach-pill {
    padding: 4px 9px;
    border-radius: 8px;
    background-color: var(--bg);
    border: 1px solid var(--border);
    overflow: hidden;
}
.chat-attach-pill.user {
    background-color: rgba(255, 255, 255, 0.16);
    border-color: rgba(255, 255, 255, 0.28);
}
.chat-attach-icon { font-size: 14px; color: var(--accent); }
.chat-attach-icon.user { color: var(--accent-fg); }
.chat-attach-text { font-size: 12px; color: var(--fg); font-weight: 600; }
.chat-attach-text.user { color: var(--accent-fg); }

.sub-card {
    padding: 12px;
    border-radius: 11px;
    background-color: var(--bg);
    border: 1px solid var(--border);
}
.meta-pill {
    padding: 3px 9px;
    border-radius: 99px;
    background-color: var(--surface);
    border: 1px solid var(--border);
}
.meta-pill-text { font-size: 12px; color: var(--fg); font-weight: 500; }

.lyrics-snippet {
    padding: 8px 10px;
    border-radius: 8px;
    background-color: var(--surface);
    border: 1px solid var(--border);
}
.lyrics-snippet-text { font-size: 12px; color: var(--muted); }
.lyrics-full { font-size: 14px; color: var(--fg); }

.progress-row { padding: 0px 26px 8px 26px; }
.ai-progress-card {
    padding: 10px 14px;
    border-radius: 14px;
    background-color: var(--surface);
    border: 1px solid var(--accent);
    min-width: 360px;
    max-width: 680px;
}
.progress-title { font-size: 13px; font-weight: 600; color: var(--fg); }
.ai-progress { height: 5px; }
.accent-icon { font-size: 20px; color: var(--accent); }

.attach-bar {
    margin: 0px 18px 6px 18px;
    padding: 8px 12px;
    border-radius: 10px;
    background-color: var(--accent-soft);
    border: 1px solid var(--accent);
}
.attach-text { font-size: 13px; font-weight: 600; color: var(--fg); }

.quick-chips {
    padding: 8px 18px 8px 18px;
    border-top-width: 1px;
    border-color: var(--border);
    background-color: var(--bg);
}
.preset-chip {
    padding: 7px 12px;
    border-radius: 10px;
    background-color: var(--surface);
    border: 1px solid var(--border);
    transition: background-color 120ms ease-out, border-color 120ms ease-out;
}
.preset-chip:hover {
    background-color: var(--accent-soft);
    border-color: var(--accent);
}
.preset-icon { font-size: 16px; color: var(--accent); }
.preset-name { font-size: 12px; font-weight: 700; color: var(--fg); }
.preset-tag { font-size: 10px; color: var(--muted); }

.voice-box {
    padding: 10px 12px;
    border-radius: 10px;
    background-color: var(--accent-soft);
    border: 1px solid var(--accent);
}
.voice-icon { font-size: 16px; color: var(--accent); }

.like-icon { font-size: 18px; color: var(--muted); }
.like-icon.active { color: #F43F5E; }

.stars-row { padding: 0px 4px; }
.star-btn {
    width: 22px;
    height: 28px;
    border-radius: 6px;
}
.star-btn:hover { background-color: var(--hover); }
.star-icon { font-size: 16px; color: var(--muted); }
.star-icon.active { color: #F59E0B; }

.ai-composer {
    padding: 10px 18px 14px 18px;
    background-color: var(--bg);
}
.composer-pill {
    padding: 6px 8px 6px 10px;
    border-radius: 14px;
    background-color: var(--surface);
    border: 1px solid var(--border);
}

.set-rail {
    width: 210px;
    padding: 14px 10px;
    border-right-width: 1px;
    border-color: var(--border);
    background-color: var(--surface);
}
.set-nav {
    padding: 9px 11px;
    border-radius: 9px;
    background-color: transparent;
}
.set-nav:hover { background-color: var(--hover); }
.set-nav.active { background-color: var(--accent-soft); }

.set-body { padding: 18px 22px 28px 22px; }
.set-card {
    padding: 16px 18px;
    border-radius: 14px;
    border: 1px solid var(--border);
    background-color: var(--surface);
}
.card-title { font-size: 15px; font-weight: 700; color: var(--fg); }
.set-label { font-size: 13px; font-weight: 600; color: var(--fg); }
.note { font-size: 12px; color: var(--muted); }
.status-ok { font-size: 13px; font-weight: 600; color: var(--ok); }
.dir-row {
    padding: 10px 12px;
    border-radius: 10px;
    background-color: var(--bg);
    border: 1px solid var(--border);
}
.mono-path { font-size: 12px; color: var(--muted); font-family: monospace; }
.skill-item {
    padding: 10px 12px;
    border-radius: 10px;
    background-color: var(--bg);
    border: 1px solid var(--border);
}
.skill-prompt { font-size: 12px; color: var(--muted); }
.skill-editor-wrap { height: 96px; }

.btn-primary {
    background-color: var(--accent);
    color: var(--accent-fg);
    border-radius: 9px;
    padding: 7px 14px;
    font-weight: 600;
}
.btn-small {
    border-radius: 8px;
    padding: 6px 12px;
    font-size: 12px;
    background-color: var(--surface);
    border: 1px solid var(--border);
    color: var(--fg);
}
.btn-small:hover { background-color: var(--hover); }
.btn-small.btn-primary {
    background-color: var(--accent);
    border-color: var(--accent);
    color: var(--accent-fg);
}
.btn-danger {
    background-color: var(--danger);
    border-color: var(--danger);
    color: #ffffff;
}

.player-bar {
    padding: 10px 18px;
    border-top-width: 1px;
    border-color: var(--border);
    background-color: var(--surface);
}
.bar-left { width: 270px; overflow: hidden; }
.bar-right { width: 270px; }
.bar-cover { width: 46px; height: 46px; border-radius: 10px; overflow: hidden; }
.bar-cover-icon { font-size: 24px; color: var(--muted); }
.bar-title { font-size: 14px; font-weight: 600; color: var(--fg); }
.bar-play {
    width: 38px;
    height: 38px;
    border-radius: 19px;
    background-color: var(--accent);
}
.bar-play-icon { font-size: 22px; color: var(--accent-fg); }
.bar-seek-wrap { width: 100%; max-width: 520px; }
.time { font-size: 11px; color: var(--muted); min-width: 36px; text-align: center; }

.cover-bg { background-color: var(--bg); }
.cover-img { }

.np-grid { padding: 24px 32px; flex-grow: 1; }
.np-left { width: 420px; }
.np-right { min-width: 320px; }
.np-card {
    padding: 20px 22px;
    border-radius: 18px;
    border: 1px solid var(--border);
    background-color: var(--surface);
    flex-grow: 1;
}
.np-seek { width: 340px; }
.big-cover-box {
    width: 280px;
    border-radius: 20px;
    overflow: hidden;
    background-color: var(--surface);
    border: 1px solid var(--border);
}
.big-cover { border-radius: 20px; overflow: hidden; }
.big-cover-icon { font-size: 110px; color: var(--muted); }
.big-title { font-size: 21px; font-weight: 700; text-align: center; color: var(--fg); }
.big-sub { font-size: 14px; color: var(--muted); text-align: center; }

.ctl {
    width: 46px;
    height: 46px;
    border-radius: 23px;
    transition: background-color 120ms ease-out;
}
.ctl:hover { background-color: var(--hover); }
.ctl-icon { font-size: 24px; color: var(--fg); }
.ctl-icon.dim { color: var(--muted); }
.ctl-icon.active { color: var(--accent); }
.ctl-main {
    width: 64px;
    height: 64px;
    border-radius: 32px;
    background-color: var(--accent);
}
.ctl-main-icon { font-size: 36px; color: var(--accent-fg); }

.queue-gen-card {
    margin: 8px 0px 0px 0px;
    padding: 10px 14px;
    border-radius: 12px;
    background-color: var(--surface);
    border: 1px solid var(--accent);
}

.modal-scrim {
    width: 100%;
    height: 100%;
    background-color: var(--scrim);
}
.modal-center {
    width: 100%;
    height: 100%;
}
.modal-card {
    width: 380px;
    padding: 18px;
    border-radius: 16px;
    background-color: var(--surface);
    border: 1px solid var(--border);
}
.modal-row {
    padding: 9px 11px;
    border-radius: 9px;
    background-color: var(--bg);
    border: 1px solid var(--border);
}
.modal-row:hover { background-color: var(--hover); }

.overlay-top { width: 100%; }
.overlay-row { width: 100%; }
.toast {
    margin: 56px 18px 0px 0px;
    padding: 10px 14px;
    border-radius: 12px;
    background-color: var(--surface);
    border: 1px solid var(--accent);
}
.toast-icon { font-size: 18px; color: var(--accent); }
.toast-text { font-size: 13px; font-weight: 600; color: var(--fg); }
