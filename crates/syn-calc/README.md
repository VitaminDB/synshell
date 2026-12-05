<div align="center">

# syn-calc

**synshell calculator — standard and scientific modes, memory, history and keyboard input.**

[Русский](README.ru.md) · [Website](https://alexeyev.dev/synshell/syn-calc/) · [AUR: synshell-bin](https://aur.archlinux.org/packages/synshell-bin) · [AUR: synshell-git](https://aur.archlinux.org/packages/synshell-git)

---

</div>

## Modes

- **Standard** — four-column keypad: digits, `+ − × ÷`, percent, sign toggle, clear and backspace.
- **Scientific** — function panel on top: `sin cos tan`, `log ln`, `√`, `x²`, `xʸ`, `1/x`, `n!`,
  `π`, `e`, parentheses and the DEG/RAD angle switch.

## Expression input

The calculator works on whole expressions entered as written: `1234.5+12×8−3.5`, `sin(30)×8+2^10`,
`(1+2)^3`, `√(16)`, `5!`. Parentheses, unary minus, right-associative power, implicit multiplication
(`2π`, `3sin(30)`) and the percent rules of a real calculator (`200+10%` = 220) are supported.
The result is previewed live while typing; `=` commits it to the history.

## Memory and history

- Memory row: `MC MR M+ M−` with an `M` badge while memory is set.
- History (button in the top right): the last computations; tapping an entry inserts its result,
  the trash button clears the list. Stored in `~/.local/state/syn-calc/history.toml` (200 entries).

## Keyboard

Digits and `+ − * / ^ % ( ) ! .` type into the expression; `Enter` computes, `Backspace` deletes,
`Escape`/`Delete` clear; `Ctrl+C` copies the shown value, `Ctrl+V` pastes an expression
(symbols outside the alphabet are dropped).

## Build and run

```sh
cargo build --profile fast-release -p syn-calc
./target/fast-release/syn-calc                      # window
./target/fast-release/syn-calc --screenshot out.png --size 380x680 --scale 2 [--sci] [--hist]
```

Packaging is through `syngui` (see the workspace `syngui-release.toml`, package `syn-calc`);
Android APK: `syngui build -t android -p syn-calc`.

## Code layout

- `src/engine.rs` — lexer, recursive-descent parser, evaluator, percent rules, number formatting,
  input edits (sign toggle, token-aware backspace); pure and unit-tested.
- `src/history.rs` — history file.
- `src/ui.rs` — display, memory row, keypads, history panel, keyboard hook.
- `styles/syn-calc.mss` — look and feel on top of the desktop theme palette.
- `i18n/*.lang` — translations (source strings are Russian).