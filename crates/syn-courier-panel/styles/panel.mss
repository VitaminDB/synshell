.grow { flex-grow: 1; }
Text { color: var(--fg); font-size: 15px; }
.muted { color: var(--muted); }
.small { font-size: 12px; }
.err { color: var(--danger); }
.pad { padding: 4px 4px; }

.root { background: var(--bg); }
.page { padding: 10px 10px 16px 10px; }

.card { background: var(--card); border-radius: 16px; padding: 12px; }
.card.head { padding: 12px 12px 12px 12px; }
.card.sheet { border: 1px solid var(--accent); }
.section { font-size: 13px; font-weight: 600; color: var(--link); padding: 0px 2px 2px 2px; }

.brand { width: 38px; height: 38px; border-radius: 19px; background: linear-gradient(135deg, var(--accent), var(--link)); justify-content: center; align-items: center; }
.brand-ic { icon-size: 20px; icon-color: var(--accent-fg); }
.title { font-size: 17px; font-weight: 600; }

.dot { width: 9px; height: 9px; border-radius: 5px; background-color: var(--muted); }
.dot.ok { background-color: #31c45a; }
.dot.busy { background-color: #f5a524; box-shadow: 0 0 8px #f5a524; }
.dot.ext { background-color: #4f9cf9; }
.dot.err-dot { background-color: var(--danger); }
.dot.off { background-color: #00000000; border: 1px solid var(--muted); }

.badge { padding: 2px 8px; border-radius: 999px; }
.badge-t { font-size: 11px; font-weight: 600; color: #ffffff; }
.eng-claude { background-color: #d97757; }
.eng-agy { background-color: #4f9cf9; }
.eng-local { background-color: #31c45a; }

.model-btn { padding: 2px 8px; border-radius: 999px; background-color: var(--bg); }
.model-tag { font-size: 11px; color: var(--link); }
.step-t { font-size: 12px; color: #f5a524; }

.chip { padding: 5px 10px; border-radius: 999px; border: 1px solid var(--muted); background-color: var(--card); }
.chip.on { border-color: var(--accent); background-color: var(--accent); }
.chip.c-claude.on { border-color: #d97757; background-color: #d97757; }
.chip.c-agy.on { border-color: #4f9cf9; background-color: #4f9cf9; }
.chip.c-local.on { border-color: #31c45a; background-color: #31c45a; }
.chip-t { font-size: 12px; color: var(--fg); }
.chip.on .chip-t { color: #ffffff; font-weight: 600; }

.btn { padding: 10px 14px; border-radius: 14px; background-color: var(--bg); color: var(--fg); icon-color: var(--fg); font-size: 14px; transition: background-color 120ms ease-out; }
.btn:pressed { background-color: var(--muted); }
.btn.flat { background-color: #00000000; icon-color: var(--muted); }
.btn.round { padding: 7px; border-radius: 999px; }
.btn.primary { background-color: var(--accent); icon-color: var(--accent-fg); color: var(--accent-fg); }
.btn.danger { background-color: var(--danger); icon-color: #ffffff; color: #ffffff; }
.btn.send { padding: 11px; }
.btn.small-btn { padding: 5px; icon-size: 17px; }
.btn.small-pill { padding: 6px 10px; border-radius: 999px; font-size: 12px; icon-size: 15px; }

.s-row { padding: 9px 8px; border-radius: 12px; background-color: #00000000; }
.s-row:pressed { background-color: var(--bg); }
.s-row.on { background-color: var(--bg); border: 1px solid var(--accent); }
.s-name { font-size: 14px; font-weight: 500; }

.msg { padding: 9px 11px; border-radius: 14px; max-width: 92%; }
.msg.in { background-color: var(--accent); align-self: flex-end; }
.msg.in .msg-t { color: var(--accent-fg); }
.msg.out { background-color: var(--bg); align-self: flex-start; }
.msg.streaming { border: 1px solid #f5a524; }
.msg-t { font-size: 13px; }

.bar-seg { height: 7px; border-radius: 4px; }
.bar-empty { background-color: var(--bg); }
.bar-fill { background-color: #31c45a; }
.bar-fill.warn { background-color: #f5a524; }
.bar-fill.crit { background-color: var(--danger); }

.composer { width: 100%; background: var(--card); padding: 8px 10px 8px 10px; border-top: 1px solid var(--bg); }
.field { background-color: var(--bg); border-radius: 16px; padding: 9px 12px; color: var(--fg); font-size: 14px; }

.nav-bar { width: 100%; background: var(--card); padding: 6px 8px 8px 8px; border-top: 1px solid var(--bg); }
.nav-item { padding: 7px 4px 6px 4px; border-radius: 12px; justify-content: center; align-items: center; }
.nav-item.on { background-color: var(--bg); }
.nav-ic { icon-size: 20px; icon-color: var(--muted); }
.nav-item.on .nav-ic { icon-color: var(--accent); }
.nav-t { font-size: 11px; color: var(--muted); }
.nav-item.on .nav-t { color: var(--accent); font-weight: 600; }

.toast { margin: 0px 12px 6px 12px; padding: 8px 14px; border-radius: 12px; background-color: #000000cc; align-self: center; }
.toast-t { color: #ffffff; font-size: 13px; }
