/* syn-calc — «Калькулятор». Палитра (--bg, --fg, --accent, …) — из [appearance]. */

.root { background-color: var(--bg); }
.grow { flex-grow: 1; }
Text { color: var(--fg); font-size: 14px; }
.muted { color: var(--muted); }
.center { text-align: center; }
.page { padding: 12px 16px 18px 16px; }

/* ── дисплей ── */
.display { padding: 6px 6px 10px 6px; }
.expr { font-size: 15px; color: var(--muted); text-align: right; }
.result { font-size: 44px; font-weight: 300; text-align: right; }
.result.error { font-size: 22px; font-weight: 500; color: #ef5350; }
.mem-chip { background-color: var(--accent); border-radius: 999px; padding: 1px 9px; }
.mem-chip-text { font-size: 11px; font-weight: 700; color: var(--accent-fg); }

/* ── строка памяти ── */
.mem-row { padding: 0px 2px 8px 2px; }
.mem-value { font-size: 12px; color: var(--muted); }

/* ── кнопки ── */
Button {
    border-radius: 14px;
    background-color: var(--surface-alt);
    color: var(--fg);
    transition: background 120ms ease;
    &:hover { background-color: var(--pressed); }
    &:pressed { background-color: var(--hover); }
}
.key { height: 56px; font-size: 22px; font-weight: 500; border-radius: 16px; }
.key.small { height: 48px; font-size: 20px; border-radius: 14px; }
.key.op { color: var(--accent); font-weight: 600; }
.key.ac { color: #ef5350; }
.key.alt { color: var(--muted); }
.key.eq {
    background-color: var(--accent);
    color: var(--accent-fg);
    font-weight: 600;
    &:hover { background-color: var(--accent-hover); }
}
.fn { height: 42px; font-size: 15px; border-radius: 12px; background-color: var(--surface); }
.fn.angle { color: var(--accent); font-weight: 700; }
.mem { height: 30px; padding: 0px 10px; font-size: 12px; border-radius: 999px; background-color: transparent; color: var(--muted); }
.mem.disabled { opacity: 0.4; }
.ghost { height: 34px; padding: 0px 10px; font-size: 13px; border-radius: 999px; background-color: transparent; color: var(--muted); }
.ghost.active { color: var(--accent); }

/* ── история ── */
.hist { padding: 2px 2px 8px 2px; }
.hist-item { padding: 8px 12px; border-radius: 14px; background-color: var(--surface-alt); }
.hist-expr { font-size: 12px; color: var(--muted); }
.hist-res { font-size: 17px; font-weight: 500; color: var(--fg); }