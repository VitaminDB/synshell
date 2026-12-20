/* ─────────────────────────────────────────────────────────────────────────
 * syndesktop-shell — встроенная тема.
 * Переменные (--bg, --accent, …) приходят из [appearance] config.toml;
 * переопределять правила — в ~/.config/synshell/theme.mss.
 * ───────────────────────────────────────────────────────────────────────── */

Text {
    color: var(--fg);
    font-size: var(--font-size);
}

.grow { flex-grow: 1; }
.muted { color: var(--muted); icon-color: var(--muted); }

.icon {
        icon-size: 20px;
    icon-color: var(--fg);
}

/* ─── Панель ─────────────────────────────────────────────────────────────── */

.panel-root { background-color: #00000000; }
.panel-hidden { background-color: #00000001; }

.panel {
    flex-grow: 1;
    /* Во всю поверхность: Reactive не растягивает ребёнка по высоте, и фон
     * кончался по содержимому (45 при поверхности 46) — у отлипшей панели
     * между ней и развёрнутым окном просвечивали обои. */
    width: 100%;
    height: 100%;
    background-color: var(--panel-bg);
    border-width: 1px;
    border-color: var(--border);
    padding: 4px 6px;
}
.panel-floating {
    border-radius: var(--radius);
}
.panel-vertical { padding: 6px 4px; }
/* Прилипшая к краю панель (`defloat`) — часть экрана, а не остров: без
 * рамки, скруглений и тени. Составной селектор сильнее `.panel` тем. */
.panel.panel-defloated {
    border-width: 0px;
    border-radius: 0px;
    box-shadow: none;
}

.panel-content { flex-grow: 1; gap: 4px; }

.applet-slot-spacer { flex-grow: 1; }
.applet-slot-taskbar { flex-grow: 100; }
.applet-spacer { flex-grow: 1; }

/* Плашка идущего звонка (synshell_ui::calls::pill): в панели после часов, на телефоне без панели —
 * своей поверхностью вверху экрана. */
.call-pill {
    padding: 3px 10px 3px 8px;
    border-radius: 999px;
    background-color: var(--success);
    transition: scale 200ms spring(520, 24);
}
.call-pill:active { scale: 0.94; }
.call-pill-ringing { animation: lock-pulse 1200ms ease-in-out infinite; }
.call-pill-icon { icon-size: 15px; icon-color: #ffffff; }
.call-pill-text { font-size: 13px; font-weight: 600; color: #ffffff; }
.call-pill-float { padding: 4px; }
.call-pill-float .call-pill { padding: 6px 14px 6px 12px; box-shadow: 0px 2px 10px #00000060; }
.call-pill-float .call-pill-icon { icon-size: 18px; }
.call-pill-float .call-pill-text { font-size: 15px; }

.applet {
    padding: 6px 9px;
    border-radius: var(--radius-sm);
    background-color: #00000000;
    transition: background-color 120ms ease-out;
}
.applet:hover { background-color: var(--hover); }

.applet-label { color: var(--fg); font-size: 13px; line-height: 20px; }
.applet-mono { font-size: 12px; }
.applet-image { width: 20px; height: 20px; }
.applet-separator { width: 1px; height: 24px; background-color: var(--border); }
.applet-separator-h { height: 1px; width: 24px; background-color: var(--border); }

.applet-launcher .icon { icon-color: var(--accent); icon-size: 22px; }

.badge {
    background-color: var(--accent);
    border-radius: 8px;
    padding: 0px 5px;
}
.badge-text { color: var(--accent-fg); font-size: 10px; font-weight: bold; }

.keyboard-label { font-weight: bold; font-size: 12px; line-height: 20px; }

.applet-clock { padding: 1px 10px; }
.clock-time { font-size: 14px; font-weight: bold; }
.clock-date { font-size: 10px; color: var(--muted); }
.clock-date-v { font-size: 10px; }
.clock-time-v { font-size: 15px; line-height: 17px; letter-spacing: 0px; }
.panel-vertical .applet-clock { padding: 3px 0px; }
.battery-pct-v { font-size: 10px; line-height: 12px; }

.battery-low .icon { icon-color: var(--danger); }

/* Пейджер столов */
.applet-workspaces { padding: 2px; }
.ws {
    min-width: 26px;
    padding: 4px 8px;
    border-radius: var(--radius-sm);
    background-color: #00000000;
    transition: background-color 120ms ease-out;
}
.ws:hover { background-color: var(--hover); }
.ws-active { background-color: var(--accent-soft); }
.ws-active:hover { background-color: var(--accent-soft); }
.ws-label { font-size: 12px; color: var(--muted); line-height: 20px; }
.ws-active .ws-label { color: var(--fg); font-weight: bold; }
.ws-urgent .ws-label { color: var(--warning); }
.ws-dot { width: 4px; height: 4px; border-radius: 2px; background-color: var(--muted); }
.ws-active .ws-dot { background-color: var(--accent); }

/* Панель задач */
.applet-taskbar { padding: 0px; }
.task {
    padding: 5px 10px;
    border-radius: var(--radius-sm);
    background-color: #00000000;
    border-width: 1px;
    border-color: #00000000;
    transition: background-color 120ms ease-out;
}
.task:hover { background-color: var(--hover); }
.task-active {
    background-color: var(--accent-soft);
    border-color: var(--accent-soft);
}
.task-active:hover { background-color: var(--accent-soft); }
.task-minimized .task-title { color: var(--muted); }
.task-urgent { border-color: var(--warning); }
.task-icon-only { padding: 5px 6px; }
.task-icon { width: 22px; height: 22px; }
.task-glyph { icon-size: 20px; }
.task-title { font-size: 13px; line-height: 22px; }
/* «+N» — окна, которым не хватило места на панели задач */
.task-more { padding: 5px 8px; }
.task-more-label { color: var(--muted); font-size: 12px; }
.panel-vertical .task-more { padding: 5px 2px; }
.task-overflow-minimized { color: var(--muted); }

/* Панель как заголовок окна: заголовок, кнопки, глобальное меню */
.applet-window-title { padding: 4px 10px; }
.window-title-icon { width: 20px; height: 20px; }
.window-title-glyph { icon-size: 18px; }
.window-title-text { font-size: 13px; font-weight: bold; line-height: 20px; }
.applet-window-buttons { padding: 0px; }
.window-button {
    padding: 5px 8px;
    border-radius: var(--radius-sm);
    background-color: #00000000;
    transition: background-color 120ms ease-out;
}
.window-button .icon { icon-size: 18px; }
.window-button:hover { background-color: var(--hover); }
.window-button-close:hover { background-color: var(--danger); }
.window-button-close:hover .icon { icon-color: #ffffff; }
.applet-appmenu { padding: 0px; }
.appmenu-item { padding: 4px 9px; border-radius: var(--radius-sm); }
.appmenu-button {
    background-color: #00000000;
    transition: background-color 120ms ease-out;
}
.appmenu-button:hover { background-color: var(--hover); }
.appmenu-open { background-color: var(--accent-soft); }
.appmenu-open:hover { background-color: var(--accent-soft); }
.appmenu-app { font-size: 13px; font-weight: bold; line-height: 20px; }
.appmenu-label { font-size: 13px; line-height: 20px; }
.menu-shortcut { font-size: 12px; color: var(--muted); }

/* ─── Всплывающие окна ───────────────────────────────────────────────────── */

.popup-backdrop { background-color: #00000000; }

.popup-card {
    background-color: var(--menu-bg);
    border-width: 1px;
    border-color: var(--border);
    border-radius: var(--radius);
    padding: 14px;
    box-shadow: 0 10px 32px var(--shadow);
}

/* Окно апплета панели (сеть, звук, батарея, календарь…) — то же стекло, что
 * панель: карточка прозрачная и обрезает по скруглениям подложку из обоев в
 * координатах экрана, тело окна поверх неё — фоном панели (`--panel-bg`, не
 * `--menu-bg`). Так полупрозрачная панель над обоями и окно над тёмным
 * окном программы одного цвета; у плавающей панели окно висит рядом с
 * зазором, у прижатой — примыкает. Составной селектор сильнее `.popup-card` тем. */
.popup-card.popup-panel { background-color: #00000000; padding: 0px; }
.popup-panel-glass { background-color: var(--panel-bg); }
.popup-panel-body { padding: 14px; }

/* Карточка, примыкающая к панели: перетекает в неё — одна фигура с
 * панелью (как в caelestia): без рамки и тени (тень ложилась на панель
 * тёмной полосой у стыка, рамка и светлая кромка тем рисовали шов),
 * угловые скругления у края панели вогнутые (`flow-edge`). */
.popup-card.popup-flow-top, .popup-card.popup-flow-bottom,
.popup-card.popup-flow-left, .popup-card.popup-flow-right {
    border-width: 0px;
    border-color: #00000000;
    box-shadow: none;
}
.popup-card.popup-flow-top {
    border-top-left-radius: 0px; border-top-right-radius: 0px;
    border-bottom-left-radius: 18px; border-bottom-right-radius: 18px;
    flow-edge: top; flow-radius: 18px; flow-color: var(--panel-bg);
}
.popup-card.popup-flow-bottom {
    border-bottom-left-radius: 0px; border-bottom-right-radius: 0px;
    border-top-left-radius: 18px; border-top-right-radius: 18px;
    flow-edge: bottom; flow-radius: 18px; flow-color: var(--panel-bg);
}
.popup-card.popup-flow-left {
    border-top-left-radius: 0px; border-bottom-left-radius: 0px;
    border-top-right-radius: 18px; border-bottom-right-radius: 18px;
    flow-edge: left; flow-radius: 18px; flow-color: var(--panel-bg);
}
.popup-card.popup-flow-right {
    border-top-right-radius: 0px; border-bottom-right-radius: 0px;
    border-top-left-radius: 18px; border-bottom-left-radius: 18px;
    flow-edge: right; flow-radius: 18px; flow-color: var(--panel-bg);
}
/* Содержимое всплывающих окон перетекает: высота списка результатов,
 * смена раздела меню запуска. */
.popup-morph { transition: size 320ms spring(420, 40); }

.popup-title { font-size: 15px; font-weight: bold; color: var(--fg); }
.popup-subtitle { font-size: 12px; color: var(--muted); margin-bottom: 6px; }
.popup-text { font-size: 13px; color: var(--fg); }
.popup-value { font-size: 13px; color: var(--muted); min-width: 40px; }
.popup-big-icon { icon-size: 30px; icon-color: var(--accent); }

.net-note { font-size: 12px; color: var(--muted); }
.net-section { font-size: 11px; font-weight: bold; color: var(--muted); padding: 2px 4px; }
.net-card {
    padding: 8px 10px;
    border-radius: 12px;
    background-color: var(--hover);
}
.net-divider { height: 1px; background-color: var(--border); margin: 2px 0px; }
.net-row {
    padding: 7px 10px;
    border-radius: 10px;
    background-color: #00000000;
    transition: background-color 100ms ease-out;
}
.net-row:hover { background-color: var(--hover); }
.net-row-static:hover { background-color: #00000000; }
.net-row-connected { background-color: var(--hover); }
.net-icon { icon-size: 20px; icon-color: var(--muted); }
.net-icon-on { icon-color: var(--accent); }
.applet-accent { icon-color: var(--accent); }
.applet-vpn-code { font-size: 11px; font-weight: bold; color: var(--accent); }
.net-seg {
    padding: 2px;
    border-radius: 8px;
    background-color: var(--surface-alt);
}
.net-seg-item {
    padding: 4px 8px;
    border-radius: 6px;
    background-color: #00000000;
}
.net-seg-item:hover { background-color: var(--hover); }
.net-seg-item-on { background-color: var(--accent); }
.net-seg-item-on:hover { background-color: var(--accent); }
.net-seg-label { font-size: 11px; color: var(--fg); }
.net-seg-label-on { font-size: 11px; font-weight: bold; color: var(--accent-fg); }
.net-chip {
    padding: 4px 9px;
    border-radius: 999px;
    background-color: var(--surface-alt);
}
.net-chip:hover { background-color: var(--accent); }
.net-chip:hover .net-chip-label { color: var(--accent-fg); }
.net-chip-on { background-color: var(--accent); }
.net-chip-label { font-size: 11px; color: var(--fg); }
.net-chip-label-on { font-size: 11px; font-weight: bold; color: var(--accent-fg); }
.net-badge {
    padding: 2px 6px;
    border-radius: 6px;
    background-color: var(--surface-alt);
}
.net-badge-label { font-size: 10px; color: var(--muted); }
.net-lock { icon-size: 13px; icon-color: var(--muted); }
.net-ssid { font-size: 13px; color: var(--fg); }
.net-hint { font-size: 11px; color: var(--muted); }
.net-refresh { padding: 4px; border-radius: var(--radius-sm); background-color: #00000000; }
.net-refresh:hover { background-color: var(--hover); }
.net-refresh-icon { icon-size: 18px; icon-color: var(--muted); }
.net-actions { padding: 2px 8px 6px 40px; }
.net-btn { padding: 5px 12px; border-radius: var(--radius-sm); background-color: var(--hover); }
.net-btn:hover { background-color: var(--accent); }
.net-btn:hover .net-btn-label { color: var(--accent-fg); }
.net-btn-label { font-size: 12px; color: var(--fg); }
.net-pass { font-size: 13px; }
.net-toast { font-size: 12px; color: var(--muted); }
.net-status { font-size: 13px; color: var(--fg); }
.net-ok { font-size: 13px; color: var(--success); }
.net-ok-icon { icon-size: 20px; icon-color: var(--success); }
.net-error { font-size: 13px; color: var(--danger); }
.net-error-icon { icon-size: 20px; icon-color: var(--danger); }
.net-spinner { width: 18px; height: 18px; color: var(--accent); }
.net-btn-primary { background-color: var(--accent); }
.net-btn-primary-label { font-size: 12px; color: var(--accent-fg); }
.net-toast-none { height: 0px; }
.net-list { background-color: #00000000; }

.menu-item {
    padding: 8px 10px;
    border-radius: var(--radius-sm);
    background-color: #00000000;
    transition: background-color 100ms ease-out;
}
.menu-item:hover { background-color: var(--hover); }
.menu-icon { icon-size: 18px; icon-color: var(--muted); }
.menu-label { font-size: 13px; }
.menu-sep { height: 1px; min-width: 180px; background-color: var(--border); }

.round-btn {
    width: 34px;
    height: 34px;
    border-radius: 17px;
    padding: 7px;
    background-color: var(--surface-alt);
    transition: background-color 100ms ease-out;
}
.round-btn:hover { background-color: var(--pressed); }

.cal-time { font-size: 26px; font-weight: bold; }
.cal-date { font-size: 13px; color: var(--muted); }

/* Завершение работы: по центру экрана над затемнённой оболочкой. */
.power-scrim { width: 100%; height: 100%; background-color: #000000a6; }
.popup-card.power-card { padding: 28px 30px 22px 30px; border-radius: 28px; box-shadow: 0 24px 64px #00000080; }
.power-title { font-size: 22px; font-weight: bold; color: var(--fg); }
.power-sub { font-size: 12px; color: var(--muted); }
.power-tile {
    width: 112px;
    padding: 10px 4px;
    border-radius: 20px;
    background-color: #00000000;
    transition: background-color 120ms ease-out;
}
.power-tile:hover { background-color: var(--hover); }
.power-circle {
    width: 68px;
    height: 68px;
    border-radius: 34px;
    padding: 20px;
    background-color: var(--surface-alt);
    transition: background-color 120ms ease-out;
}
.power-tile:hover .power-circle { background-color: var(--accent-soft); }
.power-accent { background-color: var(--accent-soft); }
.power-danger { background-color: var(--danger); }
.power-tile:hover .power-danger { background-color: var(--danger); }
.power-icon { icon-size: 28px; icon-color: var(--fg); }
.power-danger .power-icon { icon-color: #ffffff; }
.power-label { font-size: 13px; color: var(--fg); }
/* Телефон: широкие строки во всю ширину карточки. */
.power-row { width: 100%; padding: 8px 10px; border-radius: 22px; background-color: var(--surface-alt); }
.power-row .power-circle { width: 48px; height: 48px; border-radius: 24px; padding: 10px; background-color: var(--pressed); }
.power-row .power-accent { background-color: var(--accent-soft); }
.power-row .power-danger { background-color: var(--danger); }
.power-row .power-label { font-size: 16px; }
.power-link-btn { padding: 6px 14px; border-radius: 16px; background-color: #00000000; transition: background-color 120ms ease-out; }
.power-link-btn:hover { background-color: var(--hover); }
.power-link { font-size: 12px; color: var(--muted); }
.power-link-icon { icon-size: 16px; icon-color: var(--muted); }

.meter { height: 6px; }
.meter-fill { height: 6px; border-radius: 3px; background-color: var(--accent); }
.meter-rest { height: 6px; border-radius: 3px; background-color: var(--pressed); }

/* Полоски сигнала мобильной связи (modem::signal_bars) */
.sigbar { width: 3px; border-radius: 1px; }
.sigbar-1 { height: 4px; }
.sigbar-2 { height: 7px; }
.sigbar-3 { height: 10px; }
.sigbar-4 { height: 13px; }
.sigbar-on { background-color: var(--fg); }
.sigbar-off { background-color: var(--pressed); }

.chip {
    padding: 4px 10px;
    border-radius: 14px;
    background-color: var(--surface-alt);
}
.chip-on { background-color: var(--accent); }
.chip-label { font-size: 12px; }
.chip-on .chip-label { color: var(--accent-fg); }

/* ─── OSD ────────────────────────────────────────────────────────────────── */

/* Поля поверхности под тень карточки; низ = PAD_BOTTOM в osd.rs. */
.osd-surface { flex-grow: 1; padding: 48px 48px 72px 48px; }
.osd {
    padding: 14px 20px;
    max-width: 460px;
    border-radius: 18px;
    background-color: var(--menu-bg);
    border-width: 1px;
    border-color: var(--border);
}
.osd-icon { icon-size: 24px; icon-color: var(--accent); }
.osd-busy-icon { icon-size: 20px; icon-color: #3DDC84; }
.osd-value { font-size: 14px; font-weight: bold; min-width: 34px; }
/* Ширина карточки — по содержимому, но не уже прежней (300/380 px вместе с
   полями 20+20); длинная подпись сжимается и переносится. */
.osd-row { min-width: 260px; min-height: 36px; }
.osd-row-busy { min-width: 340px; }
.osd-meter { width: 184px; }
.osd-label { font-size: 14px; flex-shrink: 1; }

/* Кнопка «повернуть» при зафиксированной ориентации (как в Android). */
.rotate-suggest {
    width: 100%;
    height: 100%;
    border-radius: 999px;
    background-color: var(--accent);
    border-width: 2px;
    border-color: #ffffff50;
}
.rotate-suggest:active { scale: 0.92; }
.rotate-suggest-icon { icon-size: 36px; icon-color: var(--accent-fg); }

/* ─── Меню запуска ───────────────────────────────────────────────────────── */

.search-box {
    padding: 6px 12px;
    border-radius: var(--radius-sm);
    background-color: var(--surface-alt);
    border-width: 1px;
    border-color: var(--border);
}
.search-icon { icon-size: 20px; icon-color: var(--muted); }
.search-field {
    background-color: #00000000;
    border-width: 0px;
    font-size: 15px;
    color: var(--fg);
    caret-color: var(--accent);
}

.launcher-side-wrap { width: 190px; }
.launcher-sidebar { flex-grow: 1; }
.cat-item {
    padding: 8px 10px;
    border-radius: var(--radius-sm);
    background-color: #00000000;
    transition: background-color 100ms ease-out;
}
.cat-item:hover { background-color: var(--hover); }
.cat-item-active { background-color: var(--accent-soft); }
.cat-item-active:hover { background-color: var(--accent-soft); }

.launcher-list { flex-grow: 1; }
.launcher-row {
    padding: 6px 10px;
    border-radius: var(--radius-sm);
    background-color: #00000000;
}
.launcher-row-selected { background-color: var(--accent-soft); }
.launcher-icon { width: 32px; height: 32px; }
.launcher-icon-glyph { icon-size: 28px; icon-color: var(--accent); }
.launcher-name { font-size: 14px; }
.launcher-sub { font-size: 12px; color: var(--muted); }
.launcher-empty { font-size: 13px; color: var(--muted); padding: 16px; }

.launcher-footer {
    padding: 8px 4px 0px 4px;
    border-color: var(--border);
}
.launcher-user { font-size: 14px; font-weight: bold; }
.footer-btn {
    padding: 7px;
    border-radius: var(--radius-sm);
    background-color: #00000000;
    transition: background-color 100ms ease-out;
}
.footer-btn:hover { background-color: var(--hover); }

.launcher-fs-backdrop { background-color: var(--scrim); }
.launcher-fs { padding: 60px 40px; }
.launcher-fs-search { width: 520px; }
.launcher-fs-grid { flex-grow: 1; }
.grid-cell {
    width: 120px;
    padding: 12px 6px;
    border-radius: var(--radius);
    background-color: #00000000;
    transition: background-color 100ms ease-out;
}
.grid-cell:hover { background-color: var(--hover); }
.grid-cell-selected { background-color: var(--accent-soft); }
.grid-icon { width: 56px; height: 56px; }
.grid-icon-glyph { icon-size: 48px; icon-color: var(--accent); }
.grid-name { font-size: 12px; }

/* ─── «Недавние» (телефон) ─────────────────────────────────────────────── */

.recents { padding: 48px 0px 36px 0px; background-color: #000000b0; }
.recents-title { font-size: 20px; font-weight: 600; color: #ffffff; }
.recents-empty { font-size: 15px; color: #ffffffa0; }
.recents-row { padding: 0px 40px; }
.recents-card {
    width: 250px;
    padding: 12px;
    border-radius: 26px;
    background-color: var(--surface);
    box-shadow: 0 14px 40px #00000080;
    transition: scale 220ms spring(420, 26);
}
.recents-card:active { scale: 0.96; }
.recents-app-icon { width: 28px; height: 28px; }
.recents-app-name { font-size: 14px; font-weight: 600; color: var(--fg); }
.recents-preview { height: 420px; width: 226px; border-radius: 18px; background-color: var(--bg); padding: 16px; }
.recents-thumb { border-radius: 18px; overflow: hidden; background-color: var(--bg); }
.recents-big-icon { width: 72px; height: 72px; }
.recents-window-title { font-size: 13px; color: var(--muted); text-align: center; }
.recents-force { padding: 8px 14px; border-radius: 999px; background-color: #e5393530; }
.recents-force:active { scale: 0.94; }
.recents-force-icon { icon-size: 16px; icon-color: #ef5350; }
.recents-force-text { font-size: 13px; font-weight: 600; color: #ef5350; }
.recents-clear { padding: 10px 20px; border-radius: 999px; background-color: #ffffff22; }
.recents-clear-icon { icon-size: 20px; icon-color: #ffffff; }
.recents-clear-text { font-size: 14px; color: #ffffff; }

/* ─── «Пуск» в духе Windows 11 (style = "win11") ──────────────────────────── */

.start { padding: 6px 4px 0px 4px; }
.start-search {
    padding: 9px 16px;
    border-radius: 999px;
    background-color: var(--surface-alt);
    border-width: 1px;
    border-color: var(--border);
    transition: border-color 160ms ease-out;
}
.start-search-icon { icon-size: 20px; icon-color: var(--muted); }
.start-search-field { background-color: #00000000; border-width: 0px; font-size: 15px; color: var(--fg); caret-color: var(--accent); }
.start-body { flex-grow: 1; }
.start-scroll { flex-grow: 1; }
.start-heading { font-size: 14px; font-weight: 600; color: var(--fg); padding: 4px 6px; }
.start-caption { font-size: 12px; color: var(--muted); padding: 2px 8px 6px 8px; }
.start-empty { font-size: 13px; color: var(--muted); padding: 12px 8px; }

.start-pill {
    padding: 4px 10px 4px 12px;
    border-radius: 999px;
    background-color: var(--surface-alt);
    transition: background-color 120ms ease-out, scale 200ms spring(420, 26);
}
.start-pill:hover { background-color: var(--hover); }
.start-pill:active { scale: 0.95; }
.start-pill-text { font-size: 12px; color: var(--fg); }
.start-pill-icon { icon-size: 16px; icon-color: var(--fg); }

/* Источники меню: Linux / Android (по экземпляру) */
.start-chips { min-height: 34px; }
.start-chip {
    padding: 6px 14px 6px 10px;
    border-radius: 999px;
    background-color: var(--surface-alt);
    border-width: 1px;
    border-color: #00000000;
    transition: background-color 120ms ease-out, border-color 120ms ease-out, scale 200ms spring(420, 26);
}
.start-chip:hover { background-color: var(--hover); }
.start-chip:active { scale: 0.95; }
.start-chip-on { background-color: var(--accent); }
.start-chip-on:hover { background-color: var(--accent); }
.start-chip-text { font-size: 13px; color: var(--fg); }
.start-chip-icon { icon-size: 18px; icon-color: var(--fg); }
.start-chip-on .start-chip-text { color: var(--accent-fg); }
.start-chip-on .start-chip-icon { icon-color: var(--accent-fg); }
/* Android — фирменный зелёный значок и рамка (выбранный — как все, в цвете акцента) */
.start-chip-android { border-color: #3DDC8466; }
.start-chip-android .start-chip-icon { icon-color: #3DDC84; }
.start-chip-on .start-chip-icon { icon-color: var(--accent-fg); }
.start-android-badge { padding: 2px; border-radius: 999px; background-color: #3DDC84; }
.start-android-badge-icon { icon-size: 12px; icon-color: #10251a; }
/* Windows (Wine) — синий значок и рамка */
.start-chip-windows { border-color: #3C9CF066; }
.start-chip-windows .start-chip-icon { icon-color: #3C9CF0; }
.start-chip-on .start-chip-icon { icon-color: var(--accent-fg); }
.start-windows-badge { background-color: #3C9CF0; }
.start-windows-badge-icon { icon-color: #0b1a2a; }

.start-pinned { accent-color: var(--accent); border-color: var(--border); }
.start-tile {
    padding: 10px 2px 8px 2px;
    border-radius: var(--radius-sm);
    background-color: #00000000;
    transition: background-color 120ms ease-out, scale 220ms spring(420, 26);
}
.start-tile:hover { background-color: var(--hover); }
.start-tile:active { scale: 0.93; background-color: var(--pressed); }
.start-tile-icon { width: 36px; height: 36px; }
.start-tile-name { font-size: 12px; color: var(--fg); text-align: center; }

.start-row {
    padding: 7px 10px;
    border-radius: var(--radius-sm);
    background-color: #00000000;
    transition: background-color 120ms ease-out;
}
.start-row:hover { background-color: var(--hover); }
.start-row-body { padding: 7px 10px; }
.start-row-selected { background-color: var(--accent-soft); }
.start-row-icon { width: 32px; height: 32px; }
.start-row-icon-glyph { icon-size: 26px; icon-color: var(--accent); }
.start-row-name { font-size: 14px; color: var(--fg); }
.start-row-sub { font-size: 12px; color: var(--muted); }

.start-letter { font-size: 13px; font-weight: 700; color: var(--accent); padding: 12px 10px 4px 10px; }
.start-rail { padding: 4px 2px; border-radius: 999px; background-color: var(--surface-alt); }
.start-rail-letter {
    height: 18px; width: 22px;
    font-size: 11px; font-weight: 600; text-align: center;
    color: var(--muted);
    border-radius: 9px;
    transition: color 120ms ease-out, background-color 120ms ease-out, scale 180ms spring(500, 24);
}
.start-rail-letter-on { color: var(--accent-fg); background-color: var(--accent); scale: 1.35; }

.start-item-menu { padding: 8px; }
.start-menu-scrim { background-color: #00000018; }

/* Группы закреплённых: перенос на середину значка — объединить (кольцо),
   на край — поставить перед ним или после (черта). */
.start-tile { border-width: 2px; border-color: #00000000; }
.start-tile-merge { background-color: var(--accent-soft); border-color: var(--accent); scale: 1.06; }
.start-tile-before { border-left-color: var(--accent); }
.start-tile-after { border-right-color: var(--accent); }
.start-tile-source { background-color: var(--accent-soft); }
.start-tile-pick:hover { border-color: var(--accent); }
.start-merge {
    padding: 8px 8px 8px 12px;
    border-radius: var(--radius-sm);
    background-color: var(--accent-soft);
}
.start-merge-icon { icon-size: 20px; icon-color: var(--accent); }
.start-merge-text { font-size: 13px; color: var(--fg); }
.start-group-scrim { background-color: #00000073; }
.start-group { padding: 16px; }
.start-group-title-box {
    padding: 4px 8px;
    border-radius: var(--radius-sm);
    transition: background-color 120ms ease-out;
}
.start-group-title-box:hover { background-color: var(--hover); }
.start-group-title { font-size: 18px; font-weight: 600; color: var(--fg); }
.start-group-edit { icon-size: 16px; icon-color: var(--muted); }
.start-group-field { font-size: 16px; }
.start-group-hint { font-size: 12px; color: var(--muted); text-align: center; }

.start-footer {
    padding: 10px 6px 6px 6px;
    border-top-width: 1px;
    border-color: var(--border);
}
.start-avatar { width: 36px; height: 36px; border-radius: 18px; background-color: var(--accent); }
.start-avatar-letter { font-size: 16px; font-weight: 700; color: var(--accent-fg); text-align: center; padding: 7px 0px; }
.start-user { font-size: 14px; font-weight: 600; color: var(--fg); }
.start-footer-btn {
    padding: 8px;
    border-radius: 999px;
    background-color: #00000000;
    transition: background-color 120ms ease-out, scale 200ms spring(420, 26);
}
.start-footer-btn:hover { background-color: var(--hover); }
.start-footer-btn:active { scale: 0.9; }
.start-footer-icon { icon-size: 20px; icon-color: var(--fg); }

/* ─── Шторка (телефон) ─────────────────────────────────────────────────── */

.shade-scrim { background-color: var(--scrim); }
.shade {
    padding: 18px 14px 10px 14px;
    background-color: var(--menu-bg);
    border-bottom-left-radius: 28px;
    border-bottom-right-radius: 28px;
    box-shadow: 0 12px 36px var(--shadow);
}
.shade-time { font-size: 38px; font-weight: 300; color: var(--fg); }
.shade-date { font-size: 14px; color: var(--muted); }
.shade-head-btn {
    padding: 10px;
    border-radius: 999px;
    background-color: var(--surface-alt);
    transition: background-color 120ms ease-out, scale 200ms spring(420, 26);
}
.shade-head-btn:active { scale: 0.9; }
.shade-head-icon { icon-size: 22px; icon-color: var(--fg); }
/* камера включена (значок «используется»): зелёный, как индикатор записи */
.shade-head-active { background-color: #2e7d32; }

.shade-tile {
    padding: 10px 12px;
    border-radius: 22px;
    background-color: var(--surface-alt);
    transition: background-color 220ms ease-out, scale 220ms spring(420, 24);
}
.shade-tile:active { scale: 0.95; }
.shade-tile-on { background-color: var(--accent); }
.shade-tile-badge { padding: 6px; border-radius: 999px; background-color: #ffffff14; }
.shade-tile-icon { icon-size: 20px; icon-color: var(--fg); }
.shade-tile-on .shade-tile-icon { icon-color: var(--accent-fg); }
.shade-tile-label { font-size: 13px; font-weight: 600; color: var(--fg); }
.shade-tile-on .shade-tile-label { color: var(--accent-fg); }
.shade-tile-state { font-size: 11px; color: var(--muted); }
.shade-tile-on .shade-tile-state { color: var(--accent-fg); opacity: 0.8; }

.shade-slider { padding: 8px 12px; border-radius: 22px; background-color: var(--surface-alt); }
.shade-slider-icon { icon-size: 22px; icon-color: var(--fg); }
.shade-slider-value { font-size: 12px; color: var(--muted); }
/* кружок слева у ползунков шторки (36 px — строки одной высоты); автояркость включена — акцентный с «А» */
.shade-auto { width: 36px; height: 36px; border-radius: 18px; align-items: center; justify-content: center; }
.shade-auto-on { background-color: var(--accent); }
.shade-auto-badge { font-size: 15px; font-weight: bold; color: var(--accent-fg); }
/* фонарик: кнопка выключения (значок на акценте), кнопки оттенка «Т»/«Х» выключенные — обводкой */
.shade-auto-badge-icon { icon-size: 20px; icon-color: var(--accent-fg); }
.shade-auto-off { border: 1px solid var(--muted); }
.shade-auto-off .shade-auto-badge { color: var(--fg); }
/* шторка уведомлений — во всю высоту, лента прокручивается внутри */
.shade-notif-panel { padding-bottom: 12px; }
.shade-notif-list { overflow-clip-margin: 4px; }
.shade-notif-link .shade-tile-label { font-weight: 500; }

.shade-snd-sep { height: 1px; margin: 4px 2px; background-color: var(--border); }
.shade-snd-row { padding: 5px 6px; border-radius: 12px; }
.shade-snd-row:active { background-color: var(--pressed); }
.shade-snd-icon { icon-size: 20px; icon-color: var(--muted); }
.shade-snd-icon-on { icon-color: var(--accent); }
.shade-snd-name { width: 108px; }
.shade-snd-label { font-size: 13px; color: var(--fg); }
.shade-snd-label-on { font-weight: 600; }
.shade-snd-head { margin: 6px 0px 2px 6px; }
.shade-snd-target { padding: 3px 9px; border-radius: 999px; border: 1px solid var(--border); }
.shade-snd-target:active { background-color: var(--pressed); }
.shade-snd-target-text { font-size: 11px; color: var(--muted); }
.shade-snd-hint { font-size: 13px; color: var(--muted); }
/* горизонтально: поля по бокам шире, колонки прокручиваются; шапка уведомлений — колонкой слева */
.shade-wide { padding: 14px 24px 8px 24px; }
.shade-col { overflow-clip-margin: 4px; }
.shade-notif-side { width: 260px; }
.shade-handle { width: 44px; height: 5px; border-radius: 3px; background-color: var(--border); }

/* Список вариантов плитки (удержание или правый щелчок по плитке): карточка по центру */
.tile-menu-scrim { background-color: var(--scrim); }
/* E Ink: без полупрозрачного затемнения — шторка под списком остаётся как есть */
.tile-menu-scrim-eink { background-color: #00000000; }
.tile-menu {
    padding: 14px 10px 10px 10px;
    border-radius: 24px;
    background-color: var(--surface);
    box-shadow: 0 16px 40px var(--shadow);
}
.tile-menu-head-icon { icon-size: 22px; icon-color: var(--accent); }
.tile-menu-title { font-size: 17px; font-weight: 600; color: var(--fg); }
.tile-menu-close { padding: 6px; border-radius: 999px; }
.tile-menu-row {
    padding: 10px 12px;
    border-radius: 16px;
    background-color: #00000000;
    transition: background-color 100ms ease-out;
}
.tile-menu-row:hover { background-color: var(--hover); }
.tile-menu-row:active { background-color: var(--pressed); }
.tile-menu-row-on { background-color: var(--accent-soft); }
.tile-menu-sep { height: 1px; margin: 4px 12px; background-color: var(--border); }
.tile-menu-icon { icon-size: 20px; icon-color: var(--muted); }
.tile-menu-label { font-size: 15px; color: var(--fg); }
.tile-menu-hint { font-size: 12px; color: var(--muted); }
.tile-menu-check { icon-size: 22px; icon-color: var(--accent); }
.tile-menu-row-on .tile-menu-icon { icon-color: var(--accent); }
.tile-menu-row-on .tile-menu-label { font-weight: 600; }
/* E Ink: белая карточка в чёрной рамке, без теней и переходов; текущий пункт — инверсией */
.tile-menu.tile-menu-eink {
    background-color: #ffffff;
    border: 3px solid #000000;
    border-radius: 16px;
    box-shadow: none;
}
.tile-menu-eink .tile-menu-head-icon { icon-color: #000000; }
.tile-menu-eink .tile-menu-title { color: #000000; font-weight: 700; }
.tile-menu-eink .tile-menu-row { border-radius: 10px; }
.tile-menu-eink .tile-menu-row:hover { background-color: #00000000; }
.tile-menu-eink .tile-menu-row:active { background-color: #000000; }
.tile-menu-eink .tile-menu-icon { icon-color: #000000; }
.tile-menu-eink .tile-menu-label { color: #000000; }
.tile-menu-eink .tile-menu-hint { color: #000000; }
.tile-menu-eink .tile-menu-row-on { background-color: #000000; }
.tile-menu-eink .tile-menu-row-on .tile-menu-icon { icon-color: #ffffff; }
.tile-menu-eink .tile-menu-row-on .tile-menu-label { color: #ffffff; font-weight: 700; }
.tile-menu-eink .tile-menu-row-on .tile-menu-hint { color: #ffffff; }
.tile-menu-eink .tile-menu-check { icon-color: #ffffff; }
.tile-menu-eink .tile-menu-sep { height: 2px; background-color: #000000; }

/* ─── Уведомления ────────────────────────────────────────────────────────── */

.notif {
    padding: 14px 16px;
    border-radius: 22px;
    /* непрозрачный: всплывает поверх всего, текст под ним не должен просвечивать */
    background-color: var(--surface);
    border-width: 1px;
    border-color: var(--border);
    box-shadow: 0 8px 24px var(--shadow);
}
.notif-popups { padding: 56px; } /* = NOTIF_PAD в notifications.rs: место под тень */
.notif-critical { border-color: var(--danger); border-width: 2px; }
.notif-low { opacity: 0.92; }
/* Лента в шторке и центре уведомлений — одна группа карточек: без рамок и
   свечения тем, крупное скругление по краям группы, мелкое между карточками.
   Двойной класс — сильнее правил `.notif` в темах. */
.notif.notif-in-center {
    padding: 14px 16px;
    border-width: 0px;
    border-radius: 8px;
    box-shadow: none;
    background-color: var(--surface-alt);
}
.notif.notif-first { border-top-left-radius: 24px; border-top-right-radius: 24px; }
.notif.notif-last { border-bottom-left-radius: 24px; border-bottom-right-radius: 24px; }
.notif.notif-single { border-radius: 24px; }
.notif.notif-in-center.notif-critical { border-width: 2px; border-color: var(--danger); }
/* Значок программы — в нейтральном круге 40 px; картинка уведомления — миниатюрой справа */
.notif-plate {
    width: 40px;
    height: 40px;
    border-radius: 999px;
    background-color: #ffffff14;
    align-items: center;
    justify-content: center;
}
.notif-critical .notif-plate { background-color: var(--danger); }
.notif-image { width: 52px; height: 52px; border-radius: 12px; }
.notif-icon { width: 28px; height: 28px; }
.notif-glyph { icon-size: 22px; icon-color: var(--muted); }
.notif-app { font-size: 12px; font-weight: 500; color: var(--muted); }
.notif-time { font-size: 12px; color: var(--muted); }
/* Заголовок — цветом текста, не акцентом темы */
.notif .notif-summary { font-size: 15px; font-weight: 600; color: var(--fg); }
.notif-body { font-size: 14px; color: var(--fg); opacity: 0.72; }
.notif-close {
    padding: 2px;
    border-radius: 10px;
    background-color: #00000000;
}
.notif-close .icon { icon-size: 16px; icon-color: var(--muted); }
.notif-close:hover { background-color: var(--hover); }
.notif-actions { padding-top: 8px; }
.notif-actions.stacked .notif-action-label { text-align: center; width: 100%; }
/* Кнопки действий — тональные «таблетки» */
.notif-action {
    padding: 7px 16px;
    border-radius: 999px;
    background-color: #ffffff12;
    transition: background-color 120ms ease-out, scale 200ms spring(420, 26);
}
.notif-action:hover { background-color: #ffffff1f; }
.notif-action:active { scale: 0.95; background-color: #ffffff26; }
.notif-action-label { font-size: 13px; font-weight: 500; color: var(--fg); }
.notif-center-list { height: 420px; }

/* ─── Переключатель окон ─────────────────────────────────────────────────── */

.switch-card {
    width: 140px;
    padding: 12px 8px;
    border-radius: var(--radius);
    background-color: #00000000;
    border-width: 2px;
    border-color: #00000000;
}
.switch-card-selected {
    background-color: var(--accent-soft);
    border-color: var(--accent);
}
.switch-icon { width: 48px; height: 48px; }
.switch-title { font-size: 12px; }

/* ─── Обои и значки рабочего стола ───────────────────────────────────────── */

.wallpaper-image { flex-grow: 1; }
.desk-label { font-size: 12px; color: #ffffff; text-align: center; text-shadow: 0 1px 3px #000000cc; }

/* Виджеты рабочего стола и домашнего экрана (synshell_ui::desk). Отступ
 * карточки и её размер задаются кодом (клетки сетки), здесь — вид. */
.desk-card {
    border-radius: 22px;
    background-color: var(--surface);
    opacity: 0.95;
    box-shadow: 0px 8px 24px #00000040;
}
.desk-plain { background-color: #00000000; }
/* Настройки виджета: образцы цвета, плитки вариантов, превью, ползунки */
.desk-swatch { width: 26px; height: 26px; border-radius: 13px; border: 2px solid #ffffff30; }
.desk-swatch:hover { border-color: #ffffff90; }
.desk-swatch.on { border: 3px solid var(--fg); box-shadow: 0px 0px 0px 2px var(--accent); }
.desk-hex { width: 96px; }
.desk-hex.on { border-color: var(--accent); }
.desk-tile { min-width: 88px; padding: 8px 10px 6px 10px; border-radius: 12px; background-color: #2b3a55; border: 2px solid #00000000; align-items: center; }
.desk-tile:hover { border-color: #ffffff40; }
.desk-tile.on { border-color: var(--accent); }
.desk-tile-label { font-size: 11px; color: #ffffffb0; text-align: center; }
.desk-clock-sample { font-weight: 400; color: #ffffff; text-shadow: 0px 1px 4px #00000060; }
.desk-tabs { padding: 3px; border-radius: 10px; background-color: #ffffff10; }
.desk-tab { padding: 6px 4px; border-radius: 8px; align-items: center; }
.desk-tab:hover { background-color: #ffffff12; }
.desk-tab.on { background-color: var(--accent); }
.desk-tab-label { font-size: 13px; color: var(--fg); text-align: center; }
.desk-grip { icon-size: 18px; icon-color: var(--muted); }
.desk-close { width: 28px; height: 28px; border-radius: 14px; align-items: center; justify-content: center; }
.desk-close:hover { background-color: #ffffff18; }
.desk-slider-value { font-size: 12px; color: var(--muted); min-width: 72px; text-align: right; }

/* Календарь на столе: без своей подложки — фон у карточки виджета */
.desk-cal { background-color: #00000000; border-color: #00000000; --cal-panel-bg: #00000000; --cal-panel-border: #00000000; }
.desk-cal-weekday { font-size: 16px; font-weight: 600; text-transform: capitalize; }
.desk-cal-num { font-weight: 300; color: var(--fg); }
.desk-cal-month { font-size: 14px; color: var(--muted); text-transform: capitalize; }
.desk-plain .desk-cal-num, .desk-plain .desk-cal-month { color: #ffffff; text-shadow: 0px 1px 4px #00000080; }
.desk-title-icon { icon-size: 18px; icon-color: var(--accent); }
.desk-disk-badge { width: 32px; height: 32px; border-radius: 10px; background-color: #ffffff12; justify-content: center; align-items: center; }
.desk-disk-icon { icon-size: 18px; }
.desk-disk-name { font-size: 14px; font-weight: 600; color: var(--fg); }
.desk-disk-free { font-size: 12px; color: var(--fg); }
.desk-disk-sub { font-size: 11px; color: var(--muted); }
.desk-ai-who { font-size: 13px; font-weight: 600; color: var(--fg); }
.desk-ai-act { font-size: 12px; font-weight: 600; color: var(--fg); }
.desk-ai-dev { font-size: 12px; font-weight: 600; color: var(--fg); }
.desk-ai-model { font-size: 13px; font-weight: 600; color: var(--fg); }
.desk-ai-apps { font-size: 11px; color: var(--accent); }
.desk-ai-tier { font-size: 11px; color: var(--muted); }
.desk-ai-warn { font-size: 11px; font-weight: 600; color: var(--danger); }
.desk-ai-spec { font-size: 11px; font-weight: 700; color: var(--accent); }
.desk-ai-prefill { font-size: 11px; font-weight: 700; color: #e0af68; }
.desk-ai-row { padding: 8px; border-radius: 10px; background-color: #ffffff08; transition: background-color 150ms ease-out; }
.desk-ai-row:hover { background-color: #ffffff12; }
.desk-ai-row-busy { background-color: #ffffff10; border: 1px solid #ffffff1c; }
.desk-ai-badge { width: 32px; height: 32px; border-radius: 10px; background-color: #ffffff12; justify-content: center; align-items: center; }
.desk-ai-badge-icon { icon-size: 18px; }
.desk-ai-btn { padding: 5px; border-radius: 999px; background-color: #ffffff10; transition: background-color 120ms ease-out, scale 200ms spring(420, 26); }
.desk-ai-btn:hover { background-color: #ffffff22; }
.desk-ai-btn:active { scale: 0.9; }
.desk-ai-btn-on { background-color: var(--accent); }
.desk-ai-btn-icon { icon-size: 15px; icon-color: var(--fg); }
.desk-temp-name { font-size: 13px; color: var(--fg); }
.desk-temp-value { font-size: 14px; font-weight: 600; }
.desk-cpu-load { font-size: 26px; font-weight: 600; color: var(--fg); }
.desk-title { font-size: 14px; font-weight: 600; color: var(--fg); }
.desk-k { font-size: 12px; color: var(--muted); }
.desk-value { font-size: 20px; font-weight: 600; color: var(--fg); }
.desk-big { font-weight: 600; color: var(--fg); }
.desk-plain .desk-big, .desk-plain .desk-value { color: #ffffff; text-shadow: 0px 1px 4px #00000080; }
.desk-clock-big { font-weight: 300; color: #ffffff; text-shadow: 0px 2px 8px #00000060; }
.desk-date { font-size: 15px; color: #ffffffd0; text-shadow: 0px 1px 4px #00000060; }
.desk-note { font-size: 14px; color: var(--fg); }
.desk-plain .desk-note { color: #ffffff; text-shadow: 0px 1px 3px #000000a0; }
.desk-item { padding: 6px 2px; }
.desk-item-bg { border-radius: var(--radius-sm); background-color: #00000000; transition: background-color 150ms ease-out; }
.desk-item-bg:hover { background-color: #ffffff22; }
.desk-item-bg:active { background-color: #ffffff33; }
.desk-item-launching { animation: home-launch 900ms ease-in-out infinite; }
.desk-missing { icon-size: 40px; icon-color: #ffffff80; }
/* Режим правки: рамка, «×», ручка размера, панель внизу. */
.desk-edit-frame { border: 2px solid var(--accent); border-radius: 22px; }
.desk-x { margin: 4px; padding: 4px; border-radius: 999px; background-color: #ef5350; }
.desk-x-icon { icon-size: 14px; icon-color: #ffffff; }
.desk-resize { margin: 4px; padding: 5px; border-radius: 999px; background-color: var(--accent); }
.desk-resize-icon { icon-size: 16px; icon-color: var(--accent-fg); }
.desk-bar-place { padding: 0px 0px 22px 0px; }
.desk-bar { padding: 8px; border-radius: 999px; background-color: var(--menu-bg); box-shadow: 0px 8px 24px #00000060; }
.desk-bar-btn { padding: 10px 16px; border-radius: 999px; background-color: var(--surface-alt); transition: scale 200ms spring(420, 26); }
.desk-bar-btn:active { scale: 0.94; }
.desk-bar-icon { icon-size: 18px; icon-color: var(--fg); }
.desk-bar-label { font-size: 14px; color: var(--fg); }
.desk-gauge { color: var(--fg); }
.desk-plain .desk-gauge { color: #ffffff; }
.desk-step-value { font-size: 15px; font-weight: 600; min-width: 22px; text-align: center; }
.desk-form { max-height: 620px; }

/* Значки приложений (сетка-виджет). */
.home-app-body { padding: 10px 2px; }
.home-app {
    border-radius: 18px;
    background-color: #00000000;
    transition: background-color 180ms ease-out, scale 220ms spring(420, 28);
}
.home-app:hover { background-color: #ffffff18; }
.home-app:active { background-color: #ffffff30; scale: 0.94; }
.home-app-launching { animation: home-launch 900ms ease-in-out infinite; }
@keyframes home-launch {
    0% { opacity: 1; }
    50% { opacity: 0.45; }
    100% { opacity: 1; }
}
.home-app-icon { icon-size: 56px; }
.home-app-name { font-size: 12px; color: #ffffff; text-align: center; text-shadow: 0px 1px 3px #000000a0; }


/* Карточки метрик (прежний экран ресурсов) — общие для телефона и компьютера. */

.res-page { padding: 18px 12px 24px 12px; }
.res-clock { font-size: 40px; font-weight: 300; color: #ffffff; text-shadow: 0px 2px 8px #00000060; padding: 0px 10px 0px 4px; }
.res-date { font-size: 14px; color: #ffffffc8; padding: 0px 0px 8px 0px; }
.res-card {
    padding: 14px;
    border-radius: 22px;
    background-color: var(--surface);
    opacity: 0.95;
    box-shadow: 0px 8px 24px #00000040;
}
.res-card-icon { icon-size: 18px; icon-color: var(--accent); }
.res-card-title { font-size: 14px; font-weight: 600; color: var(--fg); }
.res-ring-value { font-size: 19px; font-weight: 600; color: var(--fg); }
.res-ring-sub { font-size: 11px; color: var(--muted); }
.res-ring-unit { font-size: 10px; color: var(--muted); }
.res-k { font-size: 12px; color: var(--muted); }
.res-net-lead { width: 20px; }
.res-net-icon { font-size: 18px; icon-color: var(--fg); }
.res-v { font-size: 12px; color: var(--fg); }
.res-big { font-size: 28px; font-weight: 600; color: var(--fg); }
.res-core-bg { width: 16px; border-radius: 5px; background-color: var(--surface-alt); }
/* без перехода высоты: данные раз в секунду, а переход 400 мс перерисовывал страницу почти непрерывно (SM-T295) */
.res-core-fill { width: 16px; border-radius: 5px; }
.res-tier-0 { background-color: #4fc3f7; }
.res-tier-1 { background-color: var(--accent); }
.res-tier-2 { background-color: #ffb74d; }
.res-tier-3 { background-color: #ef5350; }
.res-core-mhz { font-size: 9px; color: var(--muted); }
.res-section { font-size: 14px; font-weight: 600; color: #ffffff; text-shadow: 0px 1px 4px #00000080; padding: 6px 4px 0px 4px; }
.res-empty { font-size: 13px; color: #ffffffb0; padding: 4px; }
.res-rail-row { padding: 2px 2px 8px 2px; }
.res-app {
    width: 140px;
    padding: 18px 8px 10px 8px;
    border-radius: 20px;
    background-color: var(--surface);
    transition: scale 220ms spring(420, 26);
}
.res-app:active { scale: 0.95; }
.res-app-close-row { width: 140px; padding: 4px; }
.res-app-close {
    padding: 3px;
    border-radius: 999px;
    background-color: #00000040;
    transition: background-color 120ms ease-out, scale 200ms spring(420, 26);
}
.res-app-close:active { background-color: #ef5350; scale: 0.9; }
.res-app-close-icon { icon-size: 14px; icon-color: var(--fg); }
.res-app-icon { width: 44px; height: 44px; }
.res-act { width: 116px; padding: 4px 10px; margin: 2px 0px 0px 0px; border-radius: 999px; background-color: var(--surface-alt); transition: scale 200ms spring(420, 26); }
.res-act:active { scale: 0.94; }
.res-act-kill { background-color: #e5393530; }
.res-act-icon { icon-size: 15px; icon-color: var(--fg); }
.res-act-text { font-size: 12px; font-weight: 600; color: var(--fg); }
.res-act-kill .res-act-icon { icon-color: #ef5350; }
.res-act-kill .res-act-text { color: #ef5350; }
.res-app-name { font-size: 12px; font-weight: 600; color: var(--fg); text-align: center; }
.res-app-title { font-size: 10px; color: var(--muted); text-align: center; }
.res-app-badges { padding-top: 4px; }
.res-badge { padding: 2px 6px; border-radius: 999px; }
.res-badge-text { font-size: 10px; font-weight: 700; color: #ffffff; }
.res-badge-mem { background-color: #5c6bc0; }
.res-badge-cpu { background-color: #26a69a; }
.res-badge-hot { background-color: #ef5350; }

/* Половины строки — поровну, независимо от содержимого: flex-grow в syngui
 * делит свободное место без учёта содержимого (как flex-basis: 0). */
.res-half { flex-grow: 1; }

.switcher {
    padding: 12px;
    border-radius: var(--radius);
    background-color: var(--menu-bg);
    border-width: 1px;
    border-color: var(--border);
}

/* Окно пароля polkit (auth.rs) */
.auth-scrim { background-color: var(--scrim); }
.auth-card {
    width: 400px;
    padding: 28px 28px 22px 28px;
    background-color: var(--menu-bg);
    border-width: 1px;
    border-color: var(--border);
    border-radius: 20px;
    box-shadow: 0 24px 64px var(--shadow);
    animation: auth-appear 260ms ease-out-back;
}
@keyframes auth-appear {
    from { opacity: 0; scale: 0.92; }
    to { opacity: 1; scale: 1; }
}
.auth-badge {
    width: 64px; height: 64px; border-radius: 32px;
    background-color: var(--accent-soft);
    border-width: 1px; border-color: var(--accent);
}
.auth-badge-icon { icon-size: 34px; icon-color: var(--accent); color: var(--accent); }
.auth-title { font-size: 19px; font-weight: bold; color: var(--fg); }
.auth-message { font-size: 13px; color: var(--muted); text-align: center; line-height: 19px; }
.auth-chip { padding: 4px 10px; border-radius: 999px; background-color: var(--surface-alt); }
.auth-chip-icon { icon-size: 14px; icon-color: var(--muted); color: var(--muted); }
.auth-chip-label { font-size: 11px; color: var(--muted); }
.auth-who {
    width: 344px;
    padding: 10px 12px;
    border-radius: 14px;
    background-color: var(--surface-alt);
}
.auth-avatar { width: 40px; height: 40px; border-radius: 20px; background-color: var(--accent); }
.auth-avatar-letter { font-size: 18px; font-weight: bold; color: var(--accent-fg); text-align: center; margin: 9px 0px 0px 0px; }
.auth-user { font-size: 14px; font-weight: 600; color: var(--fg); }
.auth-user-hint { font-size: 12px; color: var(--muted); }
.auth-field {
    padding: 10px 12px;
    border-radius: 12px;
    background-color: var(--surface);
    border-width: 1px;
    border-color: var(--border);
    color: var(--fg);
    font-size: 15px;
    caret-color: var(--accent);
    icon-color: var(--muted);
    transition: border-color 140ms ease;
    &:focus { border-color: var(--accent); }
}
.auth-shake .auth-field { border-color: var(--danger); }
.auth-shake { animation: auth-shake 380ms ease-out; }
@keyframes auth-shake {
    from { translate-x: 0px; }
    20% { translate-x: -9px; }
    40% { translate-x: 8px; }
    60% { translate-x: -5px; }
    80% { translate-x: 3px; }
    to { translate-x: 0px; }
}
.auth-error-icon { icon-size: 16px; icon-color: var(--danger); color: var(--danger); }
.auth-error { font-size: 13px; color: var(--danger); }
.auth-link { font-size: 12px; color: var(--muted); }
.auth-link-icon { icon-size: 16px; icon-color: var(--muted); color: var(--muted); }
.auth-details { font-size: 11px; color: var(--muted); }
/* выбор срока «не спрашивать снова» */
.auth-remember-title { font-size: 11px; color: var(--muted); }
.auth-remember-chip {
    width: 80px;
    padding: 7px 4px;
    border-radius: 10px;
    background-color: var(--surface-alt);
    border-width: 1px;
    border-color: var(--border);
    transition: background-color 120ms ease, border-color 120ms ease, scale 180ms spring(420, 26);
    &:hover { background-color: var(--hover); }
    &:active { scale: 0.96; }
}
.auth-remember-chip-selected {
    background-color: var(--accent-soft);
    border-color: var(--accent);
}
.auth-remember-label { font-size: 12px; color: var(--fg); text-align: center; }
.auth-remember-chip-selected .auth-remember-label { color: var(--accent); font-weight: 600; }
/* две кнопки поровну во всю ширину карточки: (400 − 2·28 − 10) / 2 */
.auth-btn {
    width: 167px;
    height: 42px;
    padding: 11px 16px;
    border-radius: 12px;
    background-color: var(--surface-alt);
    border-width: 1px;
    border-color: var(--border);
    color: var(--fg);
    text-align: center;
    transition: background-color 120ms ease, scale 180ms spring(420, 26);
    &:hover { background-color: var(--hover); }
    &:active { scale: 0.97; }
}
.auth-btn-label { font-size: 14px; font-weight: 600; color: inherit; text-align: center; }
.auth-btn-primary {
    background-color: var(--accent);
    border-color: var(--accent);
    color: var(--accent-fg);
    &:hover { background-color: var(--accent); opacity: 0.9; }
}
.auth-btn-busy { animation: lock-pulse 900ms ease-in-out infinite; }

/* Календарь во всплывающем окне часов */
.cal {
    background-color: var(--menu-bg);
    border-color: var(--menu-bg);
    color: var(--fg);
    accent-color: var(--accent);
    --cal-panel-bg: var(--menu-bg);
    --cal-panel-border: var(--menu-bg);
    --cal-hover-bg: var(--hover);
    --cal-cell-size: 35px;
}

/* Поля ввода оболочки */
TextField {
    color: var(--fg);
    caret-color: var(--accent);
    selection-color: var(--accent-soft);
}

/* ─── Системный лоток ────────────────────────────────────────────────────── */

.applet-tray { padding: 0px; }
.tray-item {
    padding: 5px;
    border-radius: var(--radius-sm);
    background-color: #00000000;
    transition: background-color 120ms ease-out;
}
.tray-item:hover { background-color: var(--hover); }
.tray-attention { background-color: var(--accent-soft); }
.tray-more .icon { icon-size: 16px; icon-color: var(--muted); }
.menu-disabled { opacity: 0.45; }
.menu-img { width: 18px; height: 18px; }
.menu-icon-space { width: 18px; height: 18px; }

/* Заголовок задачи в две строки (опция taskbar title = "wrap"). */
.task-title-wrap { font-size: 11px; line-height: 13px; }

/* ─── Значки запуска, разделы и папки на обычной панели ──────────────────── */

.applet-app { padding: 5px 7px; }
.applet-app-running { border-bottom-width: 2px; border-color: var(--muted); }
.applet-app-active { background-color: var(--accent-soft); border-color: var(--accent); }
.applet-app-launching { animation: applet-launch 0.9s ease-in-out infinite; }
@keyframes applet-launch {
    from { opacity: 1; }
    50% { opacity: 0.45; }
    to { opacity: 1; }
}
.applet-group, .applet-folder { padding: 5px 7px; }

/* ─── Док ────────────────────────────────────────────────────────────────── *
 * Корень: .dock-root.dock-<край>.dock-style-<стиль>.dock-ind-<индикатор>
 *         .dock-hover-<эффект>.dock-launch-<анимация> (+ .dock-hidden,
 *         .dock-editing, .dock-floating).
 * Полоса — .dock-items (Fisheye): magnification, magnification-range,
 * magnification-falloff, magnification-speed; подложка может наклоняться
 * в 3D (background-rotate-x). Значок — .dock-item > .dock-icon.
 * ───────────────────────────────────────────────────────────────────────── */

.dock-root { background-color: #00000000; }
.dock-label-none { background-color: #00000000; }

/* Появление и прятанье полосы. */
.dock-slide {
    background-color: #00000000;
    transition: translate-y 320ms ease-out-cubic, translate-x 320ms ease-out-cubic, opacity 240ms ease-out;
    animation: dock-appear 520ms ease-out-back;
}
@keyframes dock-appear {
    from { opacity: 0; scale: 0.85; }
    to { opacity: 1; scale: 1; }
}
.dock-bottom.dock-hidden .dock-slide { translate-y: 160px; opacity: 0; }
.dock-top.dock-hidden .dock-slide { translate-y: -160px; opacity: 0; }
.dock-left.dock-hidden .dock-slide { translate-x: -160px; opacity: 0; }
.dock-right.dock-hidden .dock-slide { translate-x: 160px; opacity: 0; }

/* Полоса. */
.dock-items {
    padding: 6px 8px;
    gap: 4px;
    border-radius: 20px;
    magnification-falloff: cosine;
    magnification-speed: 16;
}
.dock-left .dock-items, .dock-right .dock-items { padding: 8px 6px; }
.dock-editing .dock-items { magnification: 1; }

/* Стиль «стекло» (по умолчанию). */
.dock-style-glass .dock-items {
    background-color: var(--panel-bg);
    border-width: 1px;
    border-color: #ffffff26;
    box-shadow: 0 10px 34px var(--shadow);
}

/* Стиль «полка»: наклонённая в 3D подложка и отражения значков, как в
 * Mac OS X Leopard / Cairo-Dock. */
.dock-style-shelf .dock-items {
    background: linear-gradient(180deg, #ffffff40, #ffffff12);
    border-width: 1px;
    border-color: #ffffff55;
    border-radius: 6px;
    background-rotate-x: 56deg;
    background-perspective: 420px;
    transform-origin: center bottom;
    box-shadow: 0 6px 18px var(--shadow);
}
.dock-style-shelf.dock-top .dock-items { background-rotate-x: -62deg; transform-origin: center top; }
.dock-style-shelf.dock-left .dock-items { background-rotate-x: 0deg; background-rotate-y: -62deg; transform-origin: left center; }
.dock-style-shelf.dock-right .dock-items { background-rotate-x: 0deg; background-rotate-y: 62deg; transform-origin: right center; }
.dock-style-shelf.dock-bottom .dock-icon { box-reflect: below 3px 0.28 42%; }

/* Стиль «плоский». */
.dock-style-flat .dock-items {
    background-color: var(--panel-bg);
    border-radius: 12px;
}

/* Стиль «неон». */
.dock-style-neon .dock-items {
    background-color: #0b0b16e6;
    border-width: 1px;
    border-color: var(--accent);
    border-radius: 18px;
    glow: 0 0 22px var(--accent);
}
.dock-style-neon .dock-dot { background-color: var(--accent); glow: 0 0 8px var(--accent); }

/* Без подложки — только значки. */
.dock-style-none .dock-items { background-color: #00000000; }

/* Значок. */
.dock-item {
    border-radius: 14px;
    background-color: #00000000;
    transition: translate-y 220ms ease-out-back, translate-x 220ms ease-out-back, rotate-y 700ms ease-out-cubic,
        rotate-x 300ms ease-out-cubic, background-color 150ms ease-out, glow 200ms ease-out;
}
.dock-icon { background-color: #00000000; }
.dock-icon-img-glyph { icon-color: var(--accent); }
.dock-item-open { background-color: var(--hover); }

/* Индикаторы окон. */
.dock-dots { gap: 3px; padding: 1px; }
.dock-dot {
    width: 5px;
    height: 5px;
    border-radius: 3px;
    background-color: var(--fg);
    opacity: 0.75;
}
.dock-dot-active { background-color: var(--accent); opacity: 1; }
.dock-ind-line .dock-dot { width: 16px; height: 3px; border-radius: 2px; }
.dock-left.dock-ind-line .dock-dot, .dock-right.dock-ind-line .dock-dot { width: 3px; height: 16px; }
.dock-ind-glow .dock-item-running { glow: 0 0 14px var(--accent-soft); background-color: #ffffff10; }
.dock-ind-glow .dock-dot { opacity: 0; }
.dock-item-minimized .dock-dot { opacity: 0.4; }

/* Эффекты наведения. */
.dock-bottom.dock-hover-lift .dock-item:hover { translate-y: -8px; }
.dock-top.dock-hover-lift .dock-item:hover { translate-y: 8px; }
.dock-left.dock-hover-lift .dock-item:hover { translate-x: 8px; }
.dock-right.dock-hover-lift .dock-item:hover { translate-x: -8px; }
.dock-hover-tilt .dock-item:hover { rotate-y: 24deg; rotate-x: 10deg; perspective: 220px; }
.dock-hover-spin .dock-item:hover { rotate-y: 360deg; }
.dock-hover-glow .dock-item:hover { glow: 0 0 20px var(--accent); }

/* Запуск: значок «прыгает», пока не появится окно. */
.dock-bottom.dock-launch-bounce .dock-item-launching { animation: dock-bounce-up 0.72s ease-in-out infinite; }
.dock-top.dock-launch-bounce .dock-item-launching { animation: dock-bounce-down 0.72s ease-in-out infinite; }
.dock-left.dock-launch-bounce .dock-item-launching { animation: dock-bounce-right 0.72s ease-in-out infinite; }
.dock-right.dock-launch-bounce .dock-item-launching { animation: dock-bounce-left 0.72s ease-in-out infinite; }
.dock-launch-pulse .dock-item-launching { animation: dock-pulse 0.8s ease-in-out infinite; }
.dock-launch-spin .dock-item-launching { animation: dock-spin 1.1s ease-in-out infinite; }

@keyframes dock-bounce-up {
    from { translate-y: 0px; }
    35% { translate-y: -22px; }
    60% { translate-y: 0px; }
    75% { translate-y: -6px; }
    to { translate-y: 0px; }
}
@keyframes dock-bounce-down {
    from { translate-y: 0px; }
    35% { translate-y: 22px; }
    60% { translate-y: 0px; }
    75% { translate-y: 6px; }
    to { translate-y: 0px; }
}
@keyframes dock-bounce-right {
    from { translate-x: 0px; }
    35% { translate-x: 22px; }
    60% { translate-x: 0px; }
    to { translate-x: 0px; }
}
@keyframes dock-bounce-left {
    from { translate-x: 0px; }
    35% { translate-x: -22px; }
    60% { translate-x: 0px; }
    to { translate-x: 0px; }
}
@keyframes dock-pulse {
    from { scale: 1; opacity: 1; }
    50% { scale: 0.86; opacity: 0.6; }
    to { scale: 1; opacity: 1; }
}
@keyframes dock-spin {
    from { rotate-y: 0deg; }
    to { rotate-y: 360deg; }
}

/* Окно просит внимания. */
.dock-item-urgent { animation: dock-attention 1.2s ease-in-out infinite; }
@keyframes dock-attention {
    from { rotate: 0; }
    10% { rotate: -9; }
    20% { rotate: 8; }
    30% { rotate: -6; }
    40% { rotate: 3; }
    50% { rotate: 0; }
    to { rotate: 0; }
}

/* Частицы: при наведении (.dock-fx-hover-<пресет>) и при запуске
 * (.dock-fx-launch-<пресет>). Свои — particle-* в theme.mss. */
.dock-fx-hover-sparkle { particle-preset: sparkle; particle-hover-rate: 14; }
.dock-fx-hover-magic { particle-preset: magic; particle-hover-rate: 18; }
.dock-fx-hover-embers { particle-preset: embers; particle-hover-rate: 16; }
.dock-fx-hover-bubbles { particle-preset: bubbles; particle-hover-rate: 8; }
.dock-fx-hover-hearts { particle-preset: hearts; particle-hover-rate: 6; }
.dock-fx-hover-snow { particle-preset: snow; particle-hover-rate: 10; particle-emitter: line top; }
.dock-fx-hover-trail { particle-preset: sparkle; particle-hover-rate: 40; particle-emitter: pointer; particle-lifetime: 0.35s 0.7s; }
.dock-fx-launch-stars { particle-preset: stars; particle-burst: 26; particle-speed: 60 150; }
.dock-fx-launch-sparkle { particle-preset: sparkle; particle-burst: 40; particle-speed: 30 110; }
.dock-fx-launch-confetti { particle-preset: confetti; particle-burst: 60; particle-speed: 120 260; }
.dock-fx-launch-fireworks { particle-preset: fireworks; particle-burst: 70; particle-speed: 80 200; }
.dock-fx-launch-magic { particle-preset: magic; particle-burst: 40; particle-emitter: ring; }
.dock-fx-launch-poof { particle-preset: poof; }
/* «нет» (и выключенные «Частицы» в [animations]): у излучателя по умолчанию всплеск 30 частиц */
.dock-fx-hover-none { particle-hover-rate: 0; particle-rate: 0; }
.dock-fx-launch-none { particle-burst: 0; particle-rate: 0; }
.dock-top .dock-fx-launch, .dock-top .dock-fx-hover { particle-direction: 90deg; }
.dock-left .dock-fx-launch, .dock-left .dock-fx-hover { particle-direction: 0deg; }
.dock-right .dock-fx-launch, .dock-right .dock-fx-hover { particle-direction: 180deg; }

/* Подпись над значком. */
.dock-label {
    padding: 4px 11px;
    border-radius: 9px;
    background-color: var(--menu-bg);
    border-width: 1px;
    border-color: var(--border);
    box-shadow: 0 4px 14px var(--shadow);
    animation: dock-label-in 160ms ease-out;
}
.dock-label-text { font-size: 13px; color: var(--fg); }
@keyframes dock-label-in {
    from { opacity: 0; translate-y: 4px; }
    to { opacity: 1; translate-y: 0px; }
}

/* Разделитель и прочие апплеты на доке. */
.dock-separator { background-color: #00000000; }
.dock-separator-line { width: 1px; height: 36px; background-color: var(--border); }
.dock-separator-line.dock-separator-h { width: 36px; height: 1px; }
.dock-spacer { width: 12px; height: 12px; }
.dock-applet { padding: 0px 4px; }
.dock-placeholder {
    border-width: 1px;
    border-color: var(--border);
    background-color: #ffffff0d;
}
.dock-placeholder-icon { icon-size: 20px; icon-color: var(--muted); }
.dock-placeholder-label { font-size: 10px; color: var(--muted); }

/* Значок раздела без своей картинки — сетка 2×2 (как папка на iOS). */
.group-preview {
    border-radius: 22%;
    background-color: #ffffff1f;
    border-width: 1px;
    border-color: #ffffff2e;
}
.group-preview-empty { background-color: #00000000; }
.group-preview-icon-glyph { icon-color: var(--fg); }

/* ─── Режим редактирования панелей и дока ────────────────────────────────── */

.edit-frame { background-color: #00000000; }
.edit-item {
    background-color: #00000000;
    animation: edit-wiggle 0.34s ease-in-out infinite;
}
@keyframes edit-wiggle {
    from { rotate: -2.2; }
    50% { rotate: 2.2; }
    to { rotate: -2.2; }
}
.edit-remove {
    width: 18px;
    height: 18px;
    padding: 2px;
    border-radius: 9px;
    background-color: var(--danger);
    box-shadow: 0 1px 4px var(--shadow);
}
.edit-remove .icon { icon-size: 14px; icon-color: #ffffff; }
.edit-btn {
    width: 34px;
    height: 34px;
    padding: 7px;
    border-radius: 17px;
    background-color: var(--surface-alt);
    border-width: 1px;
    border-color: var(--border);
    transition: background-color 120ms ease-out;
}
.edit-btn:hover { background-color: var(--accent-soft); }
.edit-add .icon { icon-color: var(--accent); }
.edit-done { background-color: var(--accent); }
.edit-done .icon { icon-color: var(--accent-fg); }
.edit-controls { padding: 0px 6px; }
.panel-editing { border-color: var(--accent); }

/* Окно «Добавить» и формы. */
.add-tabs { padding-bottom: 2px; }
.add-tab {
    padding: 6px 12px;
    border-radius: 14px;
    background-color: var(--surface-alt);
    transition: background-color 120ms ease-out;
}
.add-tab:hover { background-color: var(--hover); }
.add-tab-active { background-color: var(--accent); }
.add-tab-active .add-tab-label { color: var(--accent-fg); }
.add-tab-label { font-size: 13px; }
.add-hint { font-size: 12px; color: var(--muted); }
.add-scroll { flex-grow: 1; }
.add-app-icon { width: 28px; height: 28px; }
.add-app-hint { font-size: 11px; color: var(--muted); }
.add-app-picked { background-color: var(--accent-soft); }
.add-check { icon-size: 18px; icon-color: var(--muted); }
.add-check-on { icon-color: var(--accent); }
.add-applet {
    width: 96px;
    padding: 10px 4px;
    border-radius: var(--radius-sm);
    background-color: var(--surface-alt);
    transition: background-color 120ms ease-out;
}
.add-applet:hover { background-color: var(--accent-soft); }
.add-applet-icon { icon-size: 24px; icon-color: var(--accent); }
.add-applet-label { font-size: 11px; }

.form-label { font-size: 13px; color: var(--muted); min-width: 86px; }
.form-field {
    padding: 6px 10px;
    border-radius: var(--radius-sm);
    background-color: var(--surface-alt);
    border-width: 1px;
    border-color: var(--border);
    font-size: 13px;
}
.form-app-icon { width: 48px; height: 48px; }
.glyph-pick {
    width: 30px;
    height: 30px;
    padding: 5px;
    border-radius: 8px;
    background-color: var(--surface-alt);
}
.glyph-pick:hover { background-color: var(--hover); }
.glyph-pick-on { background-color: var(--accent-soft); border-width: 1px; border-color: var(--accent); }
.glyph-pick .icon { icon-size: 18px; }
.form-buttons { padding-top: 4px; }
.btn {
    padding: 7px 16px;
    border-radius: var(--radius-sm);
    background-color: var(--surface-alt);
    color: var(--fg);
    font-weight: 600;
    transition: background-color 120ms ease-out;
}
.btn-primary { background-color: var(--accent); color: var(--accent-fg); }
.btn-danger { color: var(--danger); }
.btn-primary .btn-label { color: var(--accent-fg); }
.btn-danger .btn-label { color: var(--danger); }
.btn-label { font-size: 13px; font-weight: 600; }

/* ─── Стеки: раздел или папка во всплывающем окне ────────────────────────── */

.stack-title { padding-bottom: 2px; }
.stack-empty { font-size: 13px; color: var(--muted); padding: 12px 4px; }
.stack-scroll { flex-grow: 1; }
.stack-back {
    padding: 4px;
    border-radius: 14px;
    background-color: var(--surface-alt);
}
.stack-back:hover { background-color: var(--hover); }
.stack-foot { padding-top: 4px; }

.stack-grid-item {
    width: 90px;
    padding: 10px 4px 8px 4px;
    border-radius: var(--radius);
    background-color: #00000000;
    transition: background-color 120ms ease-out, scale 160ms ease-out-back;
}
.stack-grid-item:hover { background-color: var(--hover); scale: 1.06; }
.stack-grid-label { font-size: 11px; text-align: center; }

.stack-list-item {
    padding: 6px 8px;
    border-radius: var(--radius-sm);
    background-color: #00000000;
    transition: background-color 100ms ease-out;
}
.stack-list-item:hover { background-color: var(--hover); }
.stack-list-icon { width: 28px; height: 28px; }
.stack-list-label { font-size: 13px; }

/* Веер: без карточки, подписи в «таблетках». */
.popup-card.popup-card-fan {
    background-color: #00000000;
    border-width: 0px;
    box-shadow: 0 0 0 #00000000;
    padding: 0px;
}
.stack-fan-icon-box { padding: 2px; background-color: #00000000; }
.stack-fan { padding: 4px; }
.stack-fan-item {
    padding: 2px;
    background-color: #00000000;
    transition: scale 140ms ease-out-back;
}
.stack-fan-item:hover { scale: 1.08; }
.stack-fan-label-box {
    padding: 3px 10px;
    border-radius: 10px;
    background-color: var(--menu-bg);
    box-shadow: 0 2px 8px var(--shadow);
}
.stack-fan-label { font-size: 12px; }
.stack-fan-icon { width: 44px; height: 44px; }

/* Шторка: открытые приложения */
.shade-section { font-size: 13px; font-weight: 600; color: var(--muted); }
.shade-apps-all { padding: 4px 10px; border-radius: 999px; }
.shade-apps-all:active { background-color: var(--pressed); }
.shade-apps-all-text { font-size: 13px; color: var(--accent); }
.shade-app {
    padding: 6px 6px 6px 10px;
    border-radius: 18px;
    background-color: var(--surface-alt);
    transition: scale 200ms spring(420, 26);
}
.shade-app:active { scale: 0.95; }
.shade-app-focused { border: 1px solid var(--accent); }
.shade-app-icon { width: 24px; height: 24px; }
.shade-app-name { font-size: 13px; color: var(--fg); max-width: 140px; }
.shade-app-close { padding: 4px; border-radius: 999px; }
.shade-app-close:active { background-color: var(--pressed); }
.shade-app-close-icon { icon-size: 16px; icon-color: var(--muted); }
.shade-act { padding: 4px 10px; border-radius: 999px; background-color: var(--surface-alt); }
.shade-act:active { scale: 0.94; }
.shade-act-kill { background-color: #e5393530; }
.shade-act-icon { icon-size: 15px; icon-color: var(--fg); }
.shade-act-text { font-size: 12px; font-weight: 600; color: var(--fg); }
.shade-act-kill .shade-act-icon { icon-color: #ef5350; }
.shade-act-kill .shade-act-text { color: #ef5350; }
.recents-empty-box { height: 200px; }
.recents-scroll { height: 500px; width: 100%; }

/* ─── Устройства (synlink): окно, карточка шторки, диалог спаривания ─────── */

.link-card {
    padding: 12px;
    border-radius: 20px;
    background-color: var(--surface-alt);
    border-width: 1px;
    border-color: var(--border);
    transition: background-color 240ms ease-out, border-color 240ms ease-out;
}
.link-card-on {
    background-color: var(--accent-soft);
    border-color: var(--accent-soft);
}
.link-card-slim { padding: 10px 12px; border-radius: 18px; }
/* Файл тянут над карточкой — отпустить, чтобы отправить на устройство. */
.link-card-drop { border-width: 2px; border-color: var(--accent); }
.link-drop-hint { font-size: 11px; color: var(--muted); }
.link-card-slim:active { scale: 0.97; }

.link-avatar { padding: 9px; border-radius: 999px; background-color: var(--hover); }
.link-avatar-on {
    background-color: var(--accent);
    box-shadow: 0 4px 16px var(--accent-soft);
}
.link-avatar-big { padding: 20px; }
.location-app-icon { width: 72px; height: 72px; }
.link-avatar-icon { icon-size: 22px; icon-color: var(--fg); }
.link-avatar-on .link-avatar-icon { icon-color: var(--accent-fg); }
.link-avatar-icon-big { icon-size: 44px; }

.link-name { font-size: 14px; font-weight: 600; color: var(--fg); }
.link-state { font-size: 12px; color: var(--muted); }
.link-state-on { color: var(--fg); opacity: 0.75; }

.link-chip { padding: 3px 9px 3px 7px; border-radius: 999px; background-color: var(--hover); }
.link-chip-icon { icon-size: 14px; icon-color: var(--fg); }
.link-chip-text { font-size: 11px; font-weight: 600; color: var(--fg); }
.link-chip-usb { background-color: var(--accent); }
.link-chip-usb .link-chip-icon { icon-color: var(--accent-fg); }
.link-chip-usb .link-chip-text { color: var(--accent-fg); }
.link-chip-wifi { background-color: var(--success); }
.link-chip-wifi .link-chip-icon { icon-color: #ffffff; }
.link-chip-wifi .link-chip-text { color: #ffffff; }

.link-action {
    flex-grow: 1;
    min-width: 62px;
    padding: 9px 4px 7px 4px;
    border-radius: 14px;
    background-color: var(--menu-bg);
    transition: background-color 160ms ease-out, scale 120ms ease-out;
}
.link-action:hover { background-color: var(--hover); }
.link-action:active { scale: 0.94; background-color: var(--pressed); }
.link-action-icon { icon-size: 21px; icon-color: var(--accent); }
.link-action-text { font-size: 11px; color: var(--fg); }

.link-btn { padding: 8px 16px; border-radius: 999px; background-color: var(--hover); transition: scale 120ms ease-out; }
.link-btn:hover { background-color: var(--pressed); }
.link-btn:active { scale: 0.95; }
.link-btn-primary { background-color: var(--accent); }
.link-btn-primary:hover { background-color: var(--accent); opacity: 0.9; }
.link-btn-text { font-size: 13px; font-weight: 600; color: var(--fg); }
.link-btn-primary .link-btn-text { color: var(--accent-fg); }

.link-icon-btn { padding: 5px; border-radius: var(--radius-sm); background-color: #00000000; }
.link-icon-btn:hover { background-color: var(--hover); }
.link-icon-btn-icon { icon-size: 18px; icon-color: var(--muted); }

.link-dot { width: 8px; height: 8px; border-radius: 999px; background-color: var(--muted); }
.link-dot-on { background-color: var(--success); box-shadow: 0 0 8px var(--success); }
.link-dot-warn { background-color: var(--warning); }
.link-warn { padding: 10px 12px; border-radius: 14px; background-color: var(--surface-alt); }
.link-dot-wait { background-color: var(--warning); animation: link-pulse 1100ms ease-in-out infinite; }
@keyframes link-pulse { 0% { opacity: 1; } 50% { opacity: 0.25; } 100% { opacity: 1; } }
.link-usb-icon { icon-size: 18px; icon-color: var(--muted); }
.link-usb-icon-on { icon-color: var(--accent); }
.link-usb-text { font-size: 12px; color: var(--fg); }

.link-note { font-size: 12px; color: var(--muted); }
.link-center { text-align: center; }
.link-section { font-size: 12px; font-weight: bold; color: var(--muted); }
.link-empty { padding: 18px 14px; border-radius: 18px; background-color: var(--surface-alt); }
.link-empty-icon { icon-size: 36px; icon-color: var(--muted); }

.link-pair-title { font-size: 18px; font-weight: bold; color: var(--fg); }
.link-pair-text { font-size: 13px; color: var(--muted); text-align: center; }
.link-code-box { padding: 10px 22px; border-radius: 18px; background-color: var(--surface-alt); border-width: 1px; border-color: var(--accent-soft); }
.link-code { font-size: 34px; font-weight: bold; letter-spacing: 4px; font-family: monospace; color: var(--accent); }
.link-shield { icon-size: 14px; icon-color: var(--success); }

.link-applet-on { icon-color: var(--accent); }
.link-applet-usb { icon-size: 14px; icon-color: var(--accent); }
.link-applet-battery { font-size: 11px; color: var(--muted); }

/* Меню запуска: уголок размера и настройки в меню (menu_prefs.rs) */
.menu-grip { padding: 2px; border-radius: 6px; opacity: 0.55; transition: opacity 120ms ease-out, background-color 120ms ease-out; }
.menu-grip:hover { opacity: 1; background-color: var(--hover); }
.menu-grip-icon { font-size: 14px; color: var(--muted); }
.mp { padding: 2px; }
.mp-back { padding: 6px; border-radius: 999px; transition: background-color 120ms ease-out; }
.mp-back:hover { background-color: var(--hover); }
.mp-back-icon { font-size: 22px; color: var(--fg); }
.mp-title { font-size: 17px; font-weight: 600; color: var(--fg); }
.mp-section { font-size: 12px; font-weight: 600; color: var(--muted); padding-top: 6px; }
.mp-choice { padding: 7px 12px; border-radius: 999px; border-width: 1px; border-color: var(--border); transition: background-color 120ms ease-out; }
.mp-choice:hover { background-color: var(--hover); }
.mp-choice-on { background-color: var(--accent-soft); border-color: var(--accent); }
.mp-choice-icon { font-size: 18px; color: var(--fg); }
.mp-choice-text { font-size: 13px; color: var(--fg); }
.mp-row { padding: 4px 0px; }
.mp-label { font-size: 14px; color: var(--fg); }
.mp-hint { font-size: 12px; color: var(--muted); }
.mp-btn { padding: 5px 12px; font-size: 13px; }

.assist-surface { padding: 28px 36px 44px 36px; }
.assist-box { padding: 12px 12px 10px 12px; border-radius: 20px; background-color: var(--surface-alt); border: 1px solid var(--border); transition: border-color 140ms ease-out; }
.assist-box:focus-within { border-color: var(--accent); }
.assist-brand { width: 32px; height: 32px; border-radius: 10px; background: linear-gradient(135deg, var(--accent), #8b5cf6); justify-content: center; align-items: center; }
.assist-brand-ic { icon-size: 18px; icon-color: #ffffff; }
MultilineTextEdit.assist-input { background-color: #00000000; color: var(--fg); border: 0px solid #00000000; padding: 5px 4px 6px 2px; font-size: 14px; caret-color: var(--accent); }
.assist-bar { padding: 4px 0px 0px 42px; min-height: 34px; }
.assist-pill { padding: 5px 11px; border-radius: 999px; font-size: 12px; icon-size: 16px; transition: background-color 120ms ease-out; }
.assist-pill.voice { background-color: var(--accent-soft); color: var(--accent); icon-color: var(--accent); }
.assist-pill.voice:hover { background-color: var(--accent); color: var(--accent-fg); icon-color: var(--accent-fg); }
.assist-mic { width: 34px; height: 34px; padding: 0px; border-radius: 999px; background-color: #00000000; icon-size: 19px; color: var(--muted); icon-color: var(--muted); justify-content: center; align-items: center; transition: background-color 120ms ease-out; }
.assist-mic:hover { background-color: var(--hover); icon-color: var(--fg); }
.assist-mic.rec { background-color: #00000000; icon-color: var(--muted); }
.assist-mic.rec:hover { background-color: var(--danger-soft); icon-color: var(--danger); }
.assist-mic.rec.on { background-color: var(--danger); icon-color: #ffffff; box-shadow: 0 0 0 4px var(--danger-soft); }
.assist-mic.close { width: 28px; height: 28px; icon-size: 17px; }
.assist-mic.open { width: 30px; height: 30px; icon-size: 17px; }
.assist-mic.send { background: linear-gradient(135deg, var(--accent), #8b5cf6); icon-color: var(--accent-fg); icon-size: 20px; box-shadow: 0 4px 12px var(--accent-soft); }
.assist-mic.send.empty { background: var(--hover); icon-color: var(--muted); box-shadow: none; }
.assist-mic.send:hover { icon-color: var(--accent-fg); }
.assist-mic.stop { background-color: var(--danger); icon-color: #ffffff; icon-size: 18px; }
.assist-atts { padding: 6px 2px 2px 42px; }
.assist-thumb-box { width: 72px; height: 72px; border-radius: 12px; border-width: 1px; border-color: var(--border); background-color: var(--surface-alt); }
.assist-thumb { width: 72px; height: 72px; border-radius: 12px; }
.assist-thumb-empty { background-color: var(--surface-alt); }
.assist-play { width: 30px; height: 30px; border-radius: 999px; background-color: #000000aa; justify-content: center; align-items: center; }
.assist-play-ic { icon-size: 20px; icon-color: #ffffff; }
.assist-thumb-x { width: 22px; height: 22px; padding: 0px; border-radius: 999px; background-color: #000000aa; icon-size: 14px; color: #ffffff; icon-color: #ffffff; justify-content: center; align-items: center; }
.assist-thumb-x:hover { background-color: var(--danger); }
.assist-att { font-size: 12px; background-color: var(--accent-soft); color: var(--fg); icon-color: var(--accent); }
.assist-drop { width: 100%; min-height: 120px; padding: 18px; border-radius: var(--radius-sm); border-width: 2px; border-color: var(--accent); background-color: var(--accent-soft); justify-content: center; align-items: center; }
.assist-drop-ic { icon-size: 30px; icon-color: var(--accent); }
.assist-drop-title { font-size: 15px; font-weight: 600; color: var(--fg); }
.assist-idle { padding: 2px 6px 0px 6px; }
.assist-idle-ic { icon-size: 15px; icon-color: var(--accent); }
.assist-kbd { padding: 1px 6px; border-radius: 6px; background-color: var(--surface-alt); border: 1px solid var(--border); }
.assist-kbd-text { font-size: 11px; font-weight: 600; color: var(--fg); }
.assist-hint { font-size: 12px; color: var(--muted); padding: 2px 4px; }
.assist-hint.dim { opacity: 0.72; }
.assist-user-row { padding: 0px 0px 0px 48px; }
.assist-user-bubble { padding: 8px 14px; border-radius: 18px 18px 6px 18px; background: linear-gradient(135deg, var(--accent), #8b5cf6); max-width: 520px; }
.assist-user-text { font-size: 13px; color: var(--accent-fg); }
.assist-thinking { padding: 6px 12px; border-radius: 14px; background-color: var(--surface-alt); }
.assist-tool-card { padding: 8px 12px; border-radius: 12px; background-color: var(--surface-alt); border: 1px solid var(--border); }
.assist-spin { color: var(--accent); }
.assist-tool-icon { icon-size: 16px; icon-color: var(--accent); }
.assist-tool { font-size: 13px; color: var(--fg); }
.assist-msg { padding: 2px 48px 2px 0px; }
.assist-ai-bubble { padding: 9px 14px; border-radius: 18px 18px 18px 6px; background-color: var(--surface-alt); border: 1px solid var(--border); }
.assist-avatar { width: 30px; height: 30px; border-radius: 10px; background: linear-gradient(135deg, var(--accent), #8b5cf6); justify-content: center; align-items: center; }
.assist-avatar-ic { icon-size: 16px; icon-color: var(--accent-fg); }
.assist-scroll { height: fit-content; max-height: 460px; }
.assist-answer {
    font-size: 14px; color: var(--fg); padding: 2px 8px 4px 4px;
    --md-heading-color: var(--fg); --md-link-color: var(--accent); --md-bullet-color: var(--muted); --md-checkbox-color: var(--accent);
    --md-code-bg: var(--surface-alt); --md-code-color: var(--fg); --md-code-block-bg: var(--surface-alt); --md-code-block-color: var(--fg);
    --md-quote-bg: var(--accent-soft); --md-quote-text-color: var(--fg); --md-quote-border-color: var(--accent);
    --md-table-border-color: var(--border); --md-table-header-bg: var(--surface-alt); --md-table-header-color: var(--fg); --md-table-stripe-bg: var(--hover);
    --md-hr-color: var(--border);
}
.assist-results { padding: 0px 0px 0px 40px; }
.assist-results.flat { padding: 0px; }
.assist-result { width: 240px; height: 240px; border-radius: 12px; border-width: 1px; border-color: var(--border); background-color: var(--surface-alt); }
.assist-result-img { width: 240px; height: 240px; border-radius: 12px; }
.assist-audio { width: 100%; padding: 8px 12px; border-radius: 12px; background-color: var(--surface-alt); border-width: 1px; border-color: var(--border); }
.assist-audio-name { font-size: 12px; color: var(--fg); }
.assist-video { width: 100%; height: 300px; border-radius: 12px; }
.assist-video-box { width: 100%; height: 300px; border-radius: 12px; border-width: 1px; border-color: var(--border); background-color: var(--surface-alt); }
.assist-play.big { width: 48px; height: 48px; }
.assist-progress-box { padding: 0px 0px 0px 24px; }
.assist-progress { height: 6px; border-radius: 3px; background-color: var(--surface-alt); color: var(--accent); accent-color: var(--accent); }
.assist-sep { height: 1px; background-color: var(--border); }
.assist-act { padding: 8px; border-radius: 999px; background-color: var(--surface-alt); icon-size: 20px; color: var(--fg); icon-color: var(--fg); transition: background-color 120ms ease-out; }
.assist-act:hover { background-color: var(--pressed); }
.assist-act.small { padding: 6px; icon-size: 18px; color: var(--muted); icon-color: var(--muted); background-color: #00000000; }
.assist-act.small:hover { background-color: var(--hover); icon-color: var(--fg); }
.assist-act.small.ok { icon-color: var(--success); color: var(--success); }
.assist-act.off { background-color: var(--accent-soft); icon-color: var(--danger); }
.assist-act.end { background-color: var(--danger); icon-color: #ffffff; }
.assist-ghost { background-color: #00000000; border-width: 1px; border-color: var(--border); color: var(--fg); }
.assist-ghost:hover { background-color: var(--hover); }
.assist-confirm { padding: 10px 12px; border-radius: var(--radius-sm); background-color: var(--surface-alt); border: 1px solid var(--accent); }
.assist-confirm-title { font-size: 13px; font-weight: 600; color: var(--fg); }
.assist-confirm-sum { font-size: 12px; color: var(--fg); }
.assist-voice { padding: 4px 0px; }
.assist-aura-wrap { width: 140px; height: 140px; }
.assist-aura { accent-color: var(--accent); }
.assist-center { width: 56px; height: 56px; padding: 0px; border-radius: 999px; background-color: #00000000; icon-size: 28px; icon-color: var(--accent-fg); justify-content: center; align-items: center; }
.assist-center:hover { background-color: #ffffff22; }
.assist-voice-status { font-size: 14px; font-weight: 600; color: var(--fg); text-align: center; }
.assist-voice-body { width: 100%; }
.assist-heard { padding: 8px 12px; border-radius: 14px; background: linear-gradient(135deg, var(--accent), #8b5cf6); max-width: 480px; }
.assist-heard-text { font-size: 13px; color: var(--accent-fg); }
.assist-voice-scroll { height: fit-content; max-height: 240px; }

/* ─── Заметки на рабочем столе (desk/notes.rs) ─────────────────────────── */
.desk-notes-row { padding: 4px 6px; border-radius: 8px; }
.desk-notes-row:hover { background-color: var(--hover); }
.desk-notes-title { font-size: 13px; color: var(--fg); }
.desk-notes-group { font-size: 11px; font-weight: 600; color: var(--muted); margin-top: 4px; }
.desk-notes-dot { width: 8px; height: 8px; border-radius: 4px; margin-top: 5px; background-color: var(--muted); }
.desk-notes-dot.overdue { background-color: var(--danger); }
.desk-notes-dot.today { background-color: var(--warning); }
.desk-notes-dot.event { background-color: var(--accent); }
.desk-notes-dot.tomorrow { background-color: var(--success); }
.desk-notes-dot.card { background-color: var(--accent-soft); }
.desk-notes-md {
    font-size: 13px; color: var(--fg);
    --md-heading-color: var(--fg); --md-h1-size: 20px; --md-h2-size: 17px; --md-h3-size: 15px; --md-heading-spacing: 8px;
    --md-link-color: var(--accent); --md-bullet-color: var(--muted); --md-checkbox-color: var(--accent);
    --md-code-bg: var(--surface-alt); --md-code-color: var(--fg); --md-code-block-bg: var(--surface-alt); --md-code-block-color: var(--fg);
    --md-quote-bg: var(--accent-soft); --md-quote-text-color: var(--fg); --md-quote-border-color: var(--accent);
    --md-table-border-color: var(--border); --md-table-header-bg: var(--surface-alt); --md-table-header-color: var(--fg); --md-table-stripe-bg: var(--hover);
    --md-hr-color: var(--border);
}
.desk-notes-card { border-radius: var(--radius); }
.desk-notes-head { font-size: 22px; font-weight: 700; color: #ffffff; text-shadow: 0px 1px 4px #000000a0; }
.desk-notes-open { icon-size: 20px; color: #ffffffcc; }
.desk-view-switch { padding: 3px; border-radius: 12px; background-color: var(--panel-bg); border: 1px solid var(--border); box-shadow: 0 4px 14px var(--shadow); }
.desk-view-btn { padding: 6px 10px; border-radius: 9px; }
.desk-view-btn:hover { background-color: var(--hover); }
.desk-view-btn.on { background-color: var(--accent-soft); }
.desk-view-icon { icon-size: 16px; color: var(--muted); }
.desk-view-btn.on .desk-view-icon { color: var(--accent); }
.desk-view-label { font-size: 12px; color: var(--fg); }

/* ─── История буфера обмена (апплет clipboard, Super+V) ─────────────────── */

.applet-clipboard .icon { icon-size: 20px; }
.clip-head-badge {
    width: 38px; height: 38px; border-radius: 12px;
    background-color: var(--accent-soft);
    justify-content: center; align-items: center;
}
.clip-head-icon { icon-size: 21px; icon-color: var(--accent); }
.clip-subtitle { font-size: 12px; color: var(--muted); }
.clip-clear { padding: 6px 10px; border-radius: 999px; transition: background-color 120ms; }
.clip-clear:hover { background-color: var(--danger-soft); }
.clip-clear:active { scale: 0.95; }
.clip-clear-icon { icon-size: 17px; icon-color: var(--muted); }
.clip-clear-label { font-size: 12px; color: var(--muted); }
.clip-clear:hover .clip-clear-icon { icon-color: var(--danger); }
.clip-clear:hover .clip-clear-label { color: var(--danger); }

.clip-chip {
    padding: 5px 11px; border-radius: 999px;
    background-color: var(--surface-alt);
    border-width: 1px; border-color: #00000000;
    transition: background-color 140ms, border-color 140ms;
}
.clip-chip:hover { background-color: var(--hover); }
.clip-chip:active { scale: 0.95; }
.clip-chip-on, .clip-chip-on:hover { background-color: var(--accent-soft); border-color: var(--accent); }
.clip-chip-text { font-size: 12px; font-weight: 600; color: var(--muted); }
.clip-chip-on .clip-chip-text { color: var(--accent); }
.clip-chip-icon { icon-size: 15px; icon-color: var(--muted); }
.clip-chip-on .clip-chip-icon { icon-color: var(--accent); }

.clip-scroll { padding-right: 4px; }
.clip-card {
    padding: 12px;
    border-radius: 16px;
    background-color: var(--surface-alt);
    border-width: 1px; border-color: #00000000;
    transition: background-color 140ms, border-color 140ms, scale 120ms;
}
.clip-card:hover { background-color: var(--hover); border-color: var(--border); }
.clip-card:active { scale: 0.985; }
.clip-card-sel, .clip-card-sel:hover { border-color: var(--accent); background-color: var(--hover); }
.clip-card-pinned { border-color: var(--accent-soft); }

.clip-src-icon { width: 16px; height: 16px; }
.clip-src-glyph { icon-size: 15px; icon-color: var(--accent); }
.clip-meta { font-size: 11px; color: var(--muted); }
.clip-kind { padding: 2px 8px; border-radius: 999px; background-color: var(--accent-soft); }
.clip-kind-text { font-size: 10px; font-weight: bold; color: var(--accent); }
.clip-count { font-size: 11px; font-weight: bold; color: var(--muted); }

.clip-act {
    width: 26px; height: 26px; border-radius: 999px;
    justify-content: center; align-items: center;
    opacity: 0.0;
    transition: opacity 140ms, background-color 120ms;
}
.clip-card:hover .clip-act, .clip-card-sel .clip-act { opacity: 1.0; }
.clip-act:hover { background-color: var(--pressed); }
.clip-act:active { scale: 0.9; }
.clip-act-icon { icon-size: 16px; icon-color: var(--muted); }
.clip-act-on { opacity: 1.0; }
.clip-act-on .clip-act-icon { icon-color: var(--accent); }
.clip-act-del:hover .clip-act-icon { icon-color: var(--danger); }
.clip-act-open:hover .clip-act-icon, .clip-act-pin:hover .clip-act-icon { icon-color: var(--accent); }

.clip-text { font-size: 13px; color: var(--fg); line-height: 1.35; }
.clip-more { font-size: 12px; color: var(--muted); }
.clip-md { max-height: 220px; }
.clip-md-view {
    font-size: 13px; color: var(--fg);
    --md-heading-color: var(--fg); --md-h1-size: 17px; --md-h2-size: 15px; --md-h3-size: 14px; --md-heading-spacing: 4px;
    --md-link-color: var(--accent); --md-bullet-color: var(--accent); --md-checkbox-color: var(--accent);
    --md-code-bg: var(--bg); --md-code-color: var(--fg); --md-code-block-bg: var(--bg); --md-code-block-color: var(--fg);
    --md-quote-bg: var(--accent-soft); --md-quote-text-color: var(--fg); --md-quote-border-color: var(--accent);
    --md-table-border-color: var(--border); --md-table-header-bg: var(--bg); --md-table-header-color: var(--fg); --md-table-stripe-bg: var(--hover);
    --md-hr-color: var(--border);
}
.clip-code-box {
    padding: 8px 10px; border-radius: 10px;
    background-color: var(--bg);
    border-width: 1px; border-color: var(--border);
}
.clip-code { font-family: monospace; font-size: 12px; color: var(--fg); }

.clip-link-badge {
    width: 38px; height: 38px; border-radius: 11px;
    background-color: var(--accent-soft);
    justify-content: center; align-items: center;
}
.clip-link-icon { icon-size: 20px; icon-color: var(--accent); }
.clip-link-host { font-size: 14px; font-weight: 600; color: var(--fg); }
.clip-link-url { font-size: 11px; color: var(--accent); }

.clip-swatch {
    width: 44px; height: 44px; border-radius: 12px;
    border-width: 1px; border-color: var(--border);
}
.clip-color-hex { font-size: 15px; font-weight: bold; font-family: monospace; color: var(--fg); }
.clip-color-rgb { font-size: 11px; font-family: monospace; color: var(--muted); }

.clip-image-box {
    border-radius: 12px;
    background-color: var(--bg);
    border-width: 1px; border-color: var(--border);
}
.clip-image { width: 100%; height: 100%; }
.clip-dim { font-size: 11px; color: var(--muted); }
.clip-play {
    width: 46px; height: 46px; border-radius: 999px;
    background-color: #000000aa;
    justify-content: center; align-items: center;
}
.clip-play.small { width: 26px; height: 26px; }
.clip-play-icon { icon-size: 24px; icon-color: #ffffff; }
.clip-play.small .clip-play-icon { icon-size: 16px; }

.clip-tile {
    border-radius: 10px;
    background-color: var(--bg);
    border-width: 1px; border-color: var(--border);
}
.clip-tile-glyph { icon-size: 26px; icon-color: var(--accent); }
.clip-tile-more { background-color: var(--accent-soft); }
.clip-more-count { font-size: 14px; font-weight: bold; color: var(--accent); }
.clip-app-plate { padding: 6px; border-radius: 14px; background-color: var(--bg); }
.clip-app-icon { width: 40px; height: 40px; }
.clip-file-name { font-size: 13px; font-weight: 600; color: var(--fg); }
.clip-file-dir { font-size: 11px; color: var(--muted); }
.clip-gone { color: var(--muted); }

.clip-empty { padding: 60px 20px; }
.clip-empty-icon { icon-size: 44px; icon-color: var(--muted); opacity: 0.6; }
.clip-empty-title { font-size: 14px; font-weight: 600; color: var(--fg); }
.clip-empty-hint { font-size: 12px; color: var(--muted); }
.clip-footer { font-size: 11px; color: var(--muted); }

/* Анимация подключения зарядки (телефон) */
.charge-anim-pct { font-size: 64px; font-weight: bold; color: #ffffff; }
.charge-anim-label { font-size: 17px; color: rgba(255, 255, 255, 0.72); }
.call-pill-placeholder { opacity: 0.6; padding: 3px 8px; }

/* Индикатор «ИИ управляет» (agent_indicator.rs) */
.agent-surface { padding: 6px 24px 24px 24px; }
.agent-pill {
    padding: 10px 14px 10px 10px;
    max-width: 560px;
    border-radius: 22px;
    background-color: var(--menu-bg);
    border-width: 2px;
    border-color: #A855F7;
    box-shadow: 0 8px 28px rgba(168, 85, 247, 0.35);
}
.agent-dot {
    width: 36px;
    height: 36px;
    border-radius: 18px;
    background-color: rgba(168, 85, 247, 0.18);
    justify-content: center;
    align-items: center;
}
.agent-icon { icon-size: 22px; icon-color: #A855F7; }
.agent-title { font-size: 14px; font-weight: bold; }
.agent-sub { font-size: 12px; color: var(--muted); }
.agent-stop { padding: 6px 14px; border-radius: 14px; background-color: #A855F7; color: #ffffff; }

/* Курьер: QR-код привязки на белом поле, пузыри последних сообщений. */
.courier-qr { padding: 6px; border-radius: 14px; background-color: #ffffff; }
.courier-qr-image { width: 236px; height: 236px; }
.courier-msg { padding: 6px 10px; border-radius: 14px; max-width: 290px; background-color: var(--surface-alt); }
.courier-msg-in { background-color: var(--accent-soft); }
.courier-msg-text { font-size: 12px; color: var(--fg); }
.courier-applet-on { icon-color: var(--accent); }
.courier-busy-dot { width: 6px; height: 6px; border-radius: 999px; background-color: var(--accent); }

/* Курьер: значки каналов в фирменных цветах, поле «написать Claude» таблеткой. */
.courier-avatar { padding: 9px; border-radius: 999px; background-color: var(--hover); transition: background-color 240ms ease-out; }
.courier-avatar-icon { icon-size: 22px; icon-color: var(--muted); }
.courier-wa { background-color: #25D36622; }
.courier-wa .courier-avatar-icon { icon-color: #25D366; }
.courier-wa.courier-on { background-color: #25D366; box-shadow: 0 4px 16px #25D36644; }
.courier-claude { background-color: #D9775722; }
.courier-claude .courier-avatar-icon { icon-color: #D97757; }
.courier-claude.courier-on { background-color: #D97757; box-shadow: 0 4px 16px #D9775744; }
.courier-agy { background-color: #4F9CF922; }
.courier-agy .courier-avatar-icon { icon-color: #4F9CF9; }
.courier-agy.courier-on { background-color: #4F9CF9; box-shadow: 0 4px 16px #4F9CF944; }
.courier-local { background-color: #31C45A22; }
.courier-local .courier-avatar-icon { icon-color: #31C45A; }
.courier-local.courier-on { background-color: #31C45A; box-shadow: 0 4px 16px #31C45A44; }
.courier-session-row { padding: 7px 9px; border-radius: 12px; background-color: var(--surface-alt); }
.courier-session-row.courier-session-active { border-width: 1px; border-color: var(--accent); background-color: var(--accent-soft); }
.courier-usage-bar { padding: 6px 10px; border-radius: 12px; background-color: var(--surface-alt); }
.courier-stop-btn { padding: 4px 8px; border-radius: 999px; background-color: #ec394222; }
.courier-stop-text { font-size: 11px; font-weight: 600; color: #ec3942; }
.courier-on .courier-avatar-icon { icon-color: #ffffff; }
.courier-composer {
    padding: 4px 4px 4px 14px;
    border-radius: 999px;
    background-color: var(--surface-alt);
    border-width: 1px;
    border-color: var(--border);
}
.courier-ask {
    background-color: #00000000;
    border-width: 0px;
    padding: 6px 0px;
    font-size: 13px;
    color: var(--fg);
    caret-color: var(--accent);
}
.courier-send { padding: 7px; border-radius: 999px; background-color: var(--accent); transition: scale 120ms ease-out; }
.courier-send:hover { opacity: 0.9; }
.courier-send:active { scale: 0.92; }
.courier-send-icon { icon-size: 17px; icon-color: var(--accent-fg); }
.courier-wa-card { background-color: #25D36614; border-color: #25D36640; }
.courier-ask-field { width: 100%; }
.courier-tg { background-color: #2AABEE22; }
.courier-tg .courier-avatar-icon { icon-color: #2AABEE; }
.courier-tg.courier-on { background-color: #2AABEE; box-shadow: 0 4px 16px #2AABEE44; }
.courier-tg-card { background-color: #2AABEE14; border-color: #2AABEE40; }
.courier-chip { padding: 1px 7px; border-radius: 999px; background-color: var(--hover); }
.courier-chip-text { font-size: 10px; font-weight: 600; color: var(--muted); }
.courier-tg.courier-on .courier-avatar-icon, .courier-wa.courier-on .courier-avatar-icon { icon-color: #ffffff; }

.applet-record .record-idle { icon-color: var(--muted); }
.record-on { background-color: #e5393522; }
.record-on:hover { background-color: #e5393533; }
.record-dot { width: 10px; height: 10px; border-radius: 999px; background-color: #e53935; animation: record-pulse 1400ms ease-in-out infinite; }
@keyframes record-pulse { 0% { opacity: 1; } 50% { opacity: 0.35; } 100% { opacity: 1; } }
.record-dot-saving { background-color: var(--muted); }
.record-dot-big { width: 14px; height: 14px; }
.record-time { color: var(--fg); }
.record-row { padding: 6px 10px; }
.record-live { padding: 10px; border-radius: var(--radius-sm); background-color: #e5393518; }
.record-title-icon { icon-size: 22px; icon-color: #e53935; }
.record-default { icon-size: 12px; icon-color: #e53935; }
.record-stop { background-color: #e53935; }
.record-stop:hover { background-color: #e53935; opacity: 0.9; }
.record-stop .link-btn-text { color: #ffffff; }
