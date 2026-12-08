# fast

**English** · [Русский](README_RU.md) · [ქართული](README_KA.md)

A text, code and hex editor for Windows that starts like Notepad and works
like an IDE's file panel. One native executable: Win32, Direct2D and
DirectWrite, nothing to install, files of hundreds of megabytes.

![fast with the file tree, git colors and Rust highlighting](docs/screenshots/editor.png)

## Why fast

- **Instant.** A native window, no runtime, no Electron. Opening a 300 MB
  file takes about half a second.
- **Notepad habits.** Ctrl+N, Ctrl+S, Find and Replace, Go To, Print; the
  file's encoding and line endings are kept as they were. File → Restart as
  Administrator reopens the window elevated, with every tab and unsaved change.
- **More than Notepad when you want it.** Tabs, file tree with git status,
  split view, Markdown preview, hex editor, archives as folders.
- **Also without a window.** `fast check`, `fast parse` and `fast convert`
  answer in the console.

## What it does

### Code

Highlighting for C and C++ of every standard (with the preprocessor), Rust,
Go, Zig, JavaScript, TypeScript, HTML, XML, CSS, JSON, YAML, TOML, INI,
Markdown, Makefiles, sh, PowerShell, batch files, .gitignore and nginx
mime.types. A script without an extension is recognized by its first line.
Line numbers, current line, word wrap, undo and redo, tabs.

### Markdown

![Markdown preview with a table and a task list](docs/screenshots/markdown.png)

Ctrl+Shift+M: headings, lists, task lists, tables, code, quotes, links and
footnotes. Ctrl+\ splits the window into two views of one document.

### Light and dark

![The light theme](docs/screenshots/light.png)

System, light or dark theme; editor colors and the font of your choice; on
Windows 11 the title bar and border colors too.

### Hex

![A PNG file in the hex editor, its parts tinted](docs/screenshots/hex.png)

Binary files open in the hex editor by themselves: edit, insert and delete
bytes in files of any size. Headers, sections and tables of exe, dll, ELF,
PNG and ZIP files are tinted.

### File tree and archives

![A file inside a ZIP archive, opened from the tree](docs/screenshots/archive.png)

Ctrl+B or File > Open Folder: the tree opens at the file's git repository,
colors files by git status, grays out ignored ones and filters by date.
ZIP and tar archives open like folders: a file inside opens in a tab and
Ctrl+S writes it back into the archive. File > Save As can put the document
straight into a new archive.

### In the console

![fast check, fast parse and fast convert in cmd](docs/screenshots/cli.png)

```powershell
fast check build.rs package.json logo.png     # what each file is, and its problems
fast parse package.json "scripts>build"       # a value by path
fast parse page.html "div.item > a@href"      # elements by CSS selector
fast convert Cargo.toml --to json             # json, yaml, toml, xml
fast convert README.md --to html -o README.html
fast convert notes.txt --encoding utf-8 --eol lf -o notes.txt
```

`check` names binary files by their signature (image sizes, damaged PNG
chunks, executable machine), and text files by encoding, line endings and
language; JSON, TOML, YAML and XML are parsed fully, code gets a lexical
check. `verify` tells an official release from a changed one. Exit codes:
0 done, 1 problems found or nothing matched, 2 an error.

## Two programs

| | `fastw.exe` | `fast.exe` |
|---|---|---|
| What it is | The window. Works alone. | The console. Needs `fastw.exe`. |
| `fast FILE` | The editor | Opens the editor; the console is free at once |
| `fast convert FILE` | A window: a form for what is missing, progress, the result (Copy, Save as, Show in folder) | Runs here and waits: data on standard output, messages on standard error, the command's exit code |
| From Explorer, a shortcut, a context menu | Windows | Hands over to `fastw.exe`, no console window (Windows 11 24H2 and later) |

`fast.exe` has no commands of its own: it uses the `fastw.exe` next to it,
or the first one on `PATH`, and checks it first without running it.
`fast --wait FILE` returns when the window closes, so
`git config --global core.editor "fast --wait"` works. A missing file or
format is asked for: always in a window, in a console only when a person is
at the terminal, never in a script.

## Your way

| Name | Behaviour |
|------|-----------|
| `fast` | Plain editor, one document per window (View → Tabs or `--enable-tabs` for tabs). Reads no config, saves nothing. |
| `fcode` | fast + tabs + file tree + highlighting |
| `fnote` | Notes: CherryTree documents (KeePass in fast Pro) |
| `fcalc` | Calc preview (fast Pro) |
| `slow` | Reads `%APPDATA%\fast\config.toml` |

Copy or rename either program to choose (`fastw.exe` as `fnote.exe` is the
notes window; `fast.exe` as `fnote.exe` is the same from the console).
Options, environment variables and `.fastrc` files (beside the program, in
your profile folder, in the current folder) set the rest: `--theme dark`, `--font "Cascadia Mono:11"`,
`--enable-NAME` and `--disable-NAME` for views and features,
`--disable-gpu` to draw with the CPU. `fast --help` lists everything.

## Editions

| | fast Community | fast Pro |
|---|:---:|:---:|
| Text, code, hex, Markdown, tabs, split view | ✓ | ✓ |
| File tree with git, ZIP and tar archives | ✓ | ✓ |
| `fast check`, `parse`, `convert`, `verify` | ✓ | ✓ |
| Notes: CherryTree documents (.ctd, .ctb, .ctz, .ctx) | ✓ | ✓ |
| Notes: KeePass databases (.kdbx) | | ✓ |
| 7z, RAR and other archives (with 7-Zip, WinRAR) | | ✓ |
| Calc preview: sums, currencies, dates | | ✓ |
| Image editor: ICO and PNG; image conversion | | ✓ |
| Git time travel: a file's history, restore a version | | ✓ |
| Single-file export to Markdown or HTML | | ✓ |
| License | AGPL-3.0-or-later | commercial, 30-day trial |

This repository is **fast Community**, free software under the GNU Affero
General Public License v3.0 or later ([LICENSE](LICENSE)). In fast Community
the Pro items are in the menus and say where to get them.

## Build

Rust 1.85 or later, Windows 10 or later.

- **MSVC** (default target): Visual Studio Build Tools with the C++ workload.
- **GNU**: the `x86_64-pc-windows-gnu` toolchain plus a full MinGW-w64
  (binutils with `as` and `dlltool`, for example WinLibs) on `PATH`:

  ```powershell
  cargo +stable-x86_64-pc-windows-gnu build --release
  ```

The build makes `target\release\fastw.exe` and `fast.exe`.
Tests: `cargo test --workspace`. Contributions: [CONTRIBUTING.md](CONTRIBUTING.md).

### Releases and the secure build

Every release comes in two zips, each with `fastw.exe`, `fast.exe`,
`SHA256SUMS` and its signature:

- `fast-win32-x64.zip`, the usual build;
- `fast-win32-x64-secure.zip`: `fast.exe` runs only an officially signed
  `fastw.exe`; other programs (git) run only with a valid Authenticode
  signature or from the system folder; no `.fastrc` from the current folder;
  nothing from the network.

`fast verify fast-win32-x64.zip` checks a download. Build the secure variant
with `cargo build --release --features fast/secure,fast-cli/secure`; a
self-built fast is an own build, and `FAST_RELEASE_KEY` (a public key, 64
hex digits, at build time) lets it trust your own signatures
([tools/release.ps1](tools/release.ps1), `fast-sign`).

## For developers

How fast is built and tested, with the numbers and the traps:

- [TEXTEDITOR_RUST_RND.md](https://github.com/slnknrr-dev/fastedit-gui-in-rust/blob/main/TEXTEDITOR_RUST_RND.md): design and decisions
  (Win32 in Rust, text storage, drawing, the GPU findings, editions, archives)
- [TEXTEDITOR_RUST_XP.md](https://github.com/slnknrr-dev/fastedit-gui-in-rust/blob/main/TEXTEDITOR_RUST_XP.md): experience: toolchains,
  Win32 traps, what paid off
- [TEXTEDITOR_QA_RND.md](https://github.com/slnknrr-dev/fastedit-gui-in-rust/blob/main/TEXTEDITOR_QA_RND.md): how it is tested: model tests,
  interop with real programs, UI scenarios without a framework, measuring
- [TEXTEDITOR_QA_XP.md](https://github.com/slnknrr-dev/fastedit-gui-in-rust/blob/main/TEXTEDITOR_QA_XP.md): lessons from testing

---

Yury Slinkin · [slnknrr.xyz](https://slnknrr.xyz)
