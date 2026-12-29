<div align="center">

# synpass

**Password manager for the synshell desktop — an encrypted vault under one master password, synced with your other synshell devices.**

[Русский](README.ru.md) · [Website](https://alexeyev.dev/synshell/syn-pass/) · [AUR: synpass-bin](https://aur.archlinux.org/packages/synpass-bin) · [AUR: synpass-git](https://aur.archlinux.org/packages/synpass-git)

![Passwords](docs/screenshots/list-en.png)

</div>

## Features

- **Encryption** — the vault is one file (`~/.local/share/synpass/vault.json`): the key is derived from the master password with Argon2id, entries are encrypted with XChaCha20-Poly1305.
- **Entries** — cards that fill the window: username, password, website, custom fields (PIN, phone, API key… — hidden or visible), notes, strength and a reused-password warning; a click on a line copies it.
- **Finding** — search on top (Enter copies the first match), favorites, frequently used, recent and your own groups.
- **Generator** — length, uppercase letters, digits, symbols, no look-alike characters (0/O, 1/l/I); a strength meter.
- **Large view** — the password character by character with numbering and character classes, easy to type on another device.
- **Sync** — entries are merged with devices linked through synlink (phone, other computer) in both directions; deletions reach the other devices too. A copied password goes to the shared clipboard of linked devices.
- **Safety** — auto-lock after a configurable period of inactivity (12 hours by default), clipboard cleared after a set time (here and on linked devices), change of master password, an optional security question to recover access.
- **Tray** — a click on the icon shows the window; closing it hides the window and keeps the vault unlocked until auto-lock (can be turned off).
- **Computer and phone** — a card grid with a side panel on a wide window, one column on a phone; 14 languages.

| Editing with the generator | Large view | Settings |
|---|---|---|
| ![Editing with the generator](docs/screenshots/edit-en.png) | ![Large view](docs/screenshots/big-en.png) | ![Settings](docs/screenshots/settings-en.png) |

The screenshots show a demo vault with made-up entries.

## Install

**Arch Linux (AUR)** — x86_64 and aarch64:

```sh
yay -S synpass-bin      # prebuilt
yay -S synpass-git      # built from source
```

Depends on `synshell-core`. Part of the `synshell` metapackage: `yay -S synshell-bin` installs the whole desktop. **From source:** `cargo build --release -p syn-pass` in the [synshell](../../README.md) repository.

## Command line

```sh
synpass                                             # open the window
SYNPASS_VAULT=~/other-vault.json synpass            # use another vault file
synpass --screenshot shot.png --size 1400x900 --view edit
                                                    # snapshot on a demo vault in memory
                                                    # (views: locked, list, detail, edit, big, settings)
```

## Part of synshell

synpass is one of the applications of [synshell](../../README.md) — a Wayland desktop environment in Rust for computers and phones, built on the [syngui](https://github.com/VitaminDB/syngui) UI framework.

## License

GPL-3.0-only
