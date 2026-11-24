# fast

A text and hex editor for Windows that starts like Notepad: a native Win32
window drawn with Direct2D and DirectWrite, no runtime to install.

- Open and save with the encoding and line endings kept (UTF-8, UTF-16,
  Windows-1251, Windows-1252), find and replace, go to line, printing.
- Syntax highlighting (JavaScript/TypeScript, CSS, HTML, JSON, YAML, TOML,
  INI, nginx mime.types, Markdown), line numbers, current line, word wrap,
  undo and redo, files of hundreds of megabytes.
- Split view (Ctrl+\) and Markdown preview (Ctrl+Shift+M) with headings,
  lists, task lists, quotes, tables, code and links.
- Hex editor (Ctrl+Shift+H): edit, insert and delete bytes in files of any
  size; binary files open in it by themselves.
- File tree (Ctrl+B, File > Open Folder): opens at the file's git
  repository, shows git status in color, grays out ignored files, filters
  by modified date.
- Light and dark theme, editor colors, title bar and border colors on
  Windows 10 and 11, the system Font dialog.
- Tabs: Ctrl+N or Ctrl+T, Ctrl+W, Ctrl+Tab; files from the command line
  and drag and drop open as tabs (`--disable-tabs`: one document per
  window).
- Paths through `\\?\`: files named `nul` or `con` and paths longer than
  260 characters open and save without the registry switch.
- Hex zones: headers, sections and tables of exe, dll, ELF, PNG and ZIP
  files are tinted; Markdown footnotes in the preview.
- Profiles by executable name, options and environment variables.
- `--enable-NAME` and `--disable-NAME` switch view settings and whole
  features on and off; the last one wins (`fast --help`).

## Editions

This repository is **fast Community**, free software under the GNU Affero
General Public License v3.0 or later. See [LICENSE](LICENSE).

**fast Pro** is a commercial edition on the same core. It adds the calc
preview, notes (KeePass and CherryTree), the image editor, git time travel
and single-file export. In fast Community these items are in the menus and
explain where to get them.

## Profiles

Copy or rename `fast.exe`:

| Name | Behaviour |
|------|-----------|
| `fast` | Plain editor. Reads no config, saves nothing. |
| `fcode` | fast + file tree + highlighting |
| `fnote` | Notes mode |
| `slow` | Reads `%APPDATA%\fast\config.toml` |

`fast --help` lists all options and environment variables.

## Build

Rust 1.85 or later, Windows 10 or later.

- **MSVC** (default target): Visual Studio Build Tools with the C++ workload.
- **GNU**: the `x86_64-pc-windows-gnu` toolchain plus a full MinGW-w64
  (binutils with `as` and `dlltool`, for example WinLibs) on `PATH`:

  ```powershell
  cargo +stable-x86_64-pc-windows-gnu build --release
  ```

Tests: `cargo test --workspace`.
