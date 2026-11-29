/* Просмотрщик картинок (synfiles --viewer). Сцена — из
   просмотрщика вложений synthos; цвета — палитра рабочего стола. */

.iv-window { background: #0b0c10; color: var(--fg); font-size: 13px; }

/* ── Заголовок ─────────────────────────────────────────────────── */

.iv-titlebar {
    height: 44px;
    background: var(--titlebar);
    padding: 0px 0px 0px 12px;
    align-items: center;
}
.iv-drag { height: 44px; align-items: center; }
.iv-title-tools { height: 44px; padding: 0px 6px 0px 0px; align-items: center; }
.iv-titlebar .window-controls { height: 44px; padding: 0px 4px 0px 4px; align-items: center; }
.iv-app-icon { color: var(--accent); font-size: 18px; icon-size: 18px; }
.iv-name { font-size: 13px; font-weight: 600; color: var(--fg); }
.iv-meta { font-size: 12px; color: var(--muted); }

.iv-title-btn {
    width: 34px;
    height: 32px;
    border-radius: 6px;
    justify-content: center;
    align-items: center;
    transition: background 100ms ease;
    &:hover { background: var(--hover); }
    &:pressed { background: var(--pressed); }
}
.iv-title-btn .icon { font-size: 18px; icon-size: 18px; }
.iv-title-btn.toggled { background: var(--accent-soft); }
.iv-title-btn.toggled .icon { color: var(--accent); }

/* ── Сцена ─────────────────────────────────────────────────────── */

.iv-stage { background: #0b0c10; overflow: hidden; }
.iv-backdrop { width: 100%; height: 100%; }
.iv-backdrop-empty { background: transparent; }

/* Затемнение поверх размытой копии: картинка должна оставаться главной;
   внутренняя тень — виньетка к краям. */
.iv-scrim {
    background: linear-gradient(to bottom, rgba(8, 9, 12, 0.42), rgba(8, 9, 12, 0.55) 60%, rgba(8, 9, 12, 0.74));
    box-shadow: inset 0 0 120px rgba(0, 0, 0, 0.45);
}

/* `color` — ползунки полос прокрутки и «Загрузка…» на тёмном фоне. */
.iv-viewport { background: transparent; color: #ffffff; }

.iv-hint { font-size: 14px; color: #d8dae0; }
.iv-placeholder-icon { font-size: 48px; icon-size: 48px; color: #d8dae0; opacity: 0.7; }

ToolButton.iv-nav {
    width: 44px;
    height: 44px;
    border-radius: 22px;
    background: var(--surface);
    border: 1px solid var(--border);
    color: var(--muted);
    icon-size: 26px;
    margin: 0px 16px;
    transition: background 120ms ease, transform 120ms ease;
    &:hover { background: var(--pressed); color: var(--fg); transform: scale(1.06); }
}

/* Панель инструментов: пилюля внизу по центру. */
.iv-toolbar {
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 16px;
    padding: 5px 8px;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.40);
}
.iv-bottom-gap { width: 1px; height: 6px; }

ToolButton.iv-tool {
    width: 34px;
    height: 34px;
    border-radius: 10px;
    background: transparent;
    color: var(--muted);
    icon-size: 20px;
    transition: background 100ms ease, color 100ms ease;
    &:hover { background: var(--hover); color: var(--fg); }
}

Button.iv-tool-text {
    height: 34px;
    min-width: 40px;
    padding: 0px 8px;
    border-radius: 10px;
    border-width: 0px;
    background: transparent;
    color: var(--muted);
    font-size: 12px;
    font-weight: 700;
    &:hover { background: var(--hover); color: var(--fg); }
}

.iv-tool-sep { width: 1px; height: 18px; margin: 0px 5px; background: var(--border); }
.iv-zoom { color: var(--fg); font-size: 12px; font-weight: 600; width: 52px; text-align: center; }
.iv-counter { color: var(--muted); font-size: 12px; padding: 0px 6px; }

/* Лента миниатюр над панелью. */
.iv-strip {
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 14px;
    padding: 6px;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.40);
}
.iv-thumb {
    width: 52px;
    height: 52px;
    border-radius: 9px;
    border: 2px solid transparent;
    background: var(--field);
    overflow: hidden;
    opacity: 0.62;
    transition: opacity 100ms ease, border-color 100ms ease;
    &:hover { opacity: 1; }
}
.iv-thumb-active { opacity: 1; border-color: var(--accent); }
.iv-thumb-img { width: 100%; height: 100%; }
.iv-thumb-icon { font-size: 24px; icon-size: 24px; color: var(--muted); }

/* Сведения справа сверху. */
.iv-info {
    width: 300px;
    margin: 16px 16px 0px 0px;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 12px;
    padding: 16px 18px;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.40);
}
.iv-info-title { font-size: 15px; font-weight: 600; color: var(--fg); }
.iv-info-label { font-size: 11px; color: var(--muted); }
.iv-info-value { font-size: 13px; color: var(--fg); }

.iv-message-wrap { padding: 16px 0px 0px 0px; }
.iv-message {
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 8px 14px;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.40);
}
.iv-message-text { font-size: 13px; color: var(--fg); }

/* ── Телефон ─────────────────────────────────────────────────── */

.iv-pbar { padding: 6px 4px; }
.iv-pdrag { height: 44px; align-items: center; }
.iv-pbtn {
    width: 44px;
    height: 44px;
    border-radius: 22px;
    justify-content: center;
    align-items: center;
    transition: background 120ms ease;
    &:pressed { background: var(--pressed); }
}
.iv-pbtn .icon { font-size: 22px; icon-size: 22px; color: var(--fg); }
.iv-pbtn.toggled { background: var(--accent-soft); }
.iv-pbtn.toggled .icon { color: var(--accent); }
.phone .iv-name { font-size: 15px; }
.phone ToolButton.iv-tool { width: 40px; height: 40px; }


/* ── Редактор раскладки печати нескольких картинок ─────────────── */

.iv-pl-dialog {
    width: 1120px;
    height: 740px;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 14px;
    box-shadow: 0 24px 64px rgba(0, 0, 0, 0.55);
    overflow: hidden;
    color: var(--fg);
}

.iv-pl-header {
    height: 48px;
    padding: 0px 14px 0px 16px;
    border-bottom: 1px solid var(--border);
    align-items: center;
}
.iv-pl-header-icon { font-size: 20px; icon-size: 20px; color: var(--accent); }
.iv-pl-title { font-size: 14px; font-weight: 600; color: var(--fg); }
ToolButton.iv-pl-close {
    width: 30px;
    height: 30px;
    border-radius: 8px;
    background: transparent;
    color: var(--muted);
    icon-size: 18px;
    &:hover { background: var(--hover); color: var(--fg); }
}

.iv-pl-body { overflow: hidden; }

.iv-pl-left {
    width: 230px;
    padding: 12px;
    border-right: 1px solid var(--border);
    background: var(--bg);
}

.iv-pl-center {
    padding: 16px;
    background: #14161c;
}

.iv-pl-right {
    width: 290px;
    border-left: 1px solid var(--border);
    background: var(--surface);
}
.iv-pl-right-inner { padding: 14px; }

.iv-pl-section { font-size: 12px; font-weight: 700; color: var(--fg); }
.iv-pl-label { font-size: 11px; color: var(--muted); }
.iv-pl-note { font-size: 11px; color: var(--muted); }
.iv-pl-divider { height: 1px; background: var(--border); }

.iv-pl-lib-item {
    padding: 5px 6px;
    border-radius: 8px;
    border: 1px solid transparent;
    background: transparent;
    transition: background 100ms ease, border-color 100ms ease;
    &:hover { background: var(--hover); }
}
.iv-pl-lib-item.used { background: var(--accent-soft); border-color: var(--accent); }
.iv-pl-lib-thumb {
    width: 36px;
    height: 36px;
    border-radius: 6px;
    background: var(--field);
    overflow: hidden;
}
.iv-pl-lib-thumb-img { width: 100%; height: 100%; }
.iv-pl-lib-thumb-icon { font-size: 18px; icon-size: 18px; color: var(--muted); }
.iv-pl-lib-name { font-size: 12px; color: var(--fg); }
.iv-pl-lib-add { font-size: 16px; icon-size: 16px; color: var(--muted); }
.iv-pl-badge {
    padding: 2px 6px;
    border-radius: 99px;
    background: var(--accent);
}
.iv-pl-badge-text { font-size: 11px; font-weight: 700; color: #ffffff; }

.iv-pl-sheet-frame {
    box-shadow: 0 12px 36px rgba(0, 0, 0, 0.50);
    border-radius: 2px;
    overflow: hidden;
}
.iv-pl-sheet {
    width: 100%;
    height: 100%;
    background: #ffffff;
    overflow: hidden;
}
.iv-pl-margins {
    border: 1px solid rgba(59, 130, 246, 0.30);
    background: transparent;
}
.iv-pl-img { width: 100%; height: 100%; }
.iv-pl-sel-frame {
    border: 2px solid var(--accent);
    background: rgba(59, 130, 246, 0.06);
}
.iv-pl-handle {
    background: var(--accent);
    border: 2px solid #ffffff;
    border-radius: 3px;
}
.iv-pl-guide { background: var(--accent); opacity: 0.75; }
.iv-pl-empty-hint { font-size: 13px; color: #6b7280; }

.iv-pl-page-nav { height: 34px; }
.iv-pl-page-label { font-size: 12px; font-weight: 600; color: #d8dae0; padding: 0px 6px; }
ToolButton.iv-pl-nav-btn {
    width: 30px;
    height: 30px;
    border-radius: 8px;
    background: var(--surface);
    border: 1px solid var(--border);
    color: var(--fg);
    icon-size: 18px;
    &:hover { background: var(--hover); }
}

Button.iv-pl-small-btn {
    height: 28px;
    padding: 0px 10px;
    border-radius: 7px;
    font-size: 12px;
}
Button.iv-pl-chip-btn {
    height: 26px;
    padding: 0px 8px;
    border-radius: 6px;
    font-size: 11px;
}
ToolButton.iv-pl-icon-btn {
    width: 32px;
    height: 32px;
    border-radius: 8px;
    background: var(--field);
    border: 1px solid var(--border);
    color: var(--fg);
    icon-size: 18px;
    &:hover { background: var(--hover); }
}
ToolButton.iv-pl-icon-btn.danger {
    color: #ef4444;
    &:hover { background: rgba(239, 68, 68, 0.14); }
}

.iv-pl-footer {
    height: 54px;
    padding: 0px 16px;
    border-top: 1px solid var(--border);
    align-items: center;
}
.iv-pl-summary { font-size: 12px; color: var(--muted); }
Button.iv-pl-btn {
    height: 34px;
    padding: 0px 16px;
    border-radius: 8px;
    font-size: 13px;
    font-weight: 600;
}
Button.iv-pl-btn.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: #ffffff;
}
