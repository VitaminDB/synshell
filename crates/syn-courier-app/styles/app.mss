:root {
  --bg: #0d1117;
  --card: #161b22;
  --card-alt: #1c2330;
  --border: #2a3342;
  --fg: #e6edf3;
  --muted: #8b949e;
  --accent: #388bfd;
  --accent-fg: #ffffff;
  --ok: #3fb950;
  --warn: #d29922;
  --danger: #f85149;
}

.grow { flex-grow: 1; }
Text { color: var(--fg); font-size: 15px; }
.muted { color: var(--muted); }
.small { font-size: 12px; }
.mono { font-size: 13px; color: #c9d1d9; }
.err { color: var(--danger); }
.ok-t { color: var(--ok); }

.root { background: var(--bg); width: 100%; height: 100%; }
.page { padding: 12px 12px 24px 12px; }

.card { background: var(--card); border-radius: 16px; padding: 14px; border: 1px solid var(--border); }
.card-title { font-size: 13px; font-weight: 600; color: var(--accent); }
.title { font-size: 19px; font-weight: 700; }

.brand { width: 42px; height: 42px; border-radius: 13px; background: linear-gradient(135deg, #388bfd, #2ea043); justify-content: center; align-items: center; }
.brand-ic { icon-size: 22px; icon-color: #ffffff; }

.status-pill { padding: 5px 11px; border-radius: 999px; background-color: var(--card-alt); }
.status-pill.on { background-color: #163322; border: 1px solid #2ea043; }
.status-pill.wait { background-color: #33270d; border: 1px solid #d29922; }
.status-pill.off { background-color: #35161a; border: 1px solid #f85149; }
.status-t { font-size: 12px; font-weight: 600; }

.dot { width: 9px; height: 9px; border-radius: 5px; background-color: var(--muted); }
.dot.ok { background-color: var(--ok); }
.dot.wait { background-color: var(--warn); }
.dot.off { background-color: var(--danger); }

.metric { background: var(--card-alt); border-radius: 12px; padding: 9px 10px; }
.metric-val { font-size: 16px; font-weight: 700; }
.metric-lbl { font-size: 11px; color: var(--muted); }

.field { background-color: var(--bg); border: 1px solid var(--border); border-radius: 12px; padding: 10px 12px; color: var(--fg); font-size: 14px; }

.btn { padding: 11px 14px; border-radius: 12px; background-color: var(--card-alt); color: var(--fg); icon-color: var(--fg); font-size: 14px; font-weight: 600; }
.btn:pressed { background-color: var(--border); }
.btn.primary { background-color: var(--accent); color: var(--accent-fg); icon-color: var(--accent-fg); }
.btn.success { background-color: #238636; color: #ffffff; icon-color: #ffffff; }
.btn.danger { background-color: #b62324; color: #ffffff; icon-color: #ffffff; }
.btn.flat { background-color: #00000000; padding: 8px; icon-color: var(--muted); }

.peer-row { background-color: var(--card-alt); border-radius: 12px; padding: 9px 11px; }
.role-badge { padding: 2px 8px; border-radius: 999px; }
.role-host { background-color: #1f6feb; }
.role-client { background-color: #238636; }
.role-t { font-size: 11px; font-weight: 600; color: #ffffff; }

.log-row { padding: 6px 8px; border-radius: 8px; background-color: var(--bg); }
.log-dir { font-size: 12px; font-weight: 700; color: var(--accent); }
.log-dir.err { color: var(--danger); }
.log-dir.ok { color: var(--ok); }
.log-t { font-size: 13px; }
