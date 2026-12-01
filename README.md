# fast

A text and hex editor for Windows that starts like Notepad: a native Win32
window drawn with Direct2D and DirectWrite, no runtime to install.

- Open and save with the encoding and line endings kept (UTF-8, UTF-16,
  Windows-1251, Windows-1252), find and replace, go to line, printing.
- Syntax highlighting: JavaScript, TypeScript, C and C++ of every standard
  (with the preprocessor), Rust, Go, Zig, Makefiles, HTML, XML, CSS, JSON,
  YAML, TOML, INI, nginx mime.types, Markdown, sh, PowerShell, batch files,
  .gitignore and .npmignore; scripts without an extension by their first
  line. Line numbers, current line, word wrap, undo and redo, files of
  hundreds of megabytes.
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
- Archives in the file tree: ZIP (also jar, nupkg, vsix, whl) and tar
  (also .tar.gz) open as folders; a file inside one opens in a tab and
  Ctrl+S writes it back into the archive (other entries are copied as they
  are). Opening an archive shows it in the tree. File > Save As has an
  Archive field: notes.txt with ZIP is saved as notes.zip holding
  notes.txt. Indexes are read once per version of the archive, a .tar.gz
  is unpacked once into a temporary file, entries read lately stay in
  memory. fast Pro adds 7z, RAR and the other kinds of an installed
  7-Zip or WinRAR.
- Drawing: Direct2D on the GPU without waiting for the screen refresh, and
  highlighting worked out once per line, not on every repaint.
  `--disable-gpu` draws with the CPU; `--enable-gpu` draws through
  Direct3D 11 on the GPU the system prefers, `--enable-gpu-igpu` and
  `--disable-gpu-igpu` on the integrated or the discrete one (Help >
  About shows which).
- `.fastrc`: default options, one file beside fast.exe, one in
  %UserProfile%, one in the current folder (later ones win), for example
  `--enable-gpu --theme dark`; `--no-config` skips them.

## Commands without a window

```powershell
fast check build.rs package.json logo.png    # what each file is, and its problems
fast parse package.json "scripts>build"      # a value by path
fast parse page.html "div.item > a@href"     # elements by CSS-like selector
fast convert Cargo.toml --to json            # json, yaml, toml, xml
fast convert README.md --to html -o README.html
fast convert notes.txt --encoding utf-8 --eol lf -o notes.txt
```

- `check`: binary files by signature (image sizes, damaged PNG chunks,
  executable machine and subsystem, cut-off ZIP and PDF files); text by
  encoding, line endings and language (by name, by its first line, or by
  trying every highlighter). JSON, TOML, YAML and XML are parsed fully;
  code gets a lexical check: unclosed strings, comments and brackets.
- `parse`: a path `some>path>0>value` in JSON, YAML and TOML (`*` for every
  child, `-1` for the last item); a selector in XML and HTML ending in
  `@attr`, `::text` or `::html`. Strings print as they are; `--json` prints
  JSON literals, `--ascii-only` escapes everything outside ASCII.
- Exit codes: 0 done, 1 problems found or nothing matched, 2 an error.
  `-` reads standard input.

`fast.exe` is a window program: a console does not wait for it. The build
also makes `fastc.exe`, a console program: copy it next to `fast.exe` as
`fast.com`, and `fast check …` in cmd or PowerShell runs there (`.com`
comes before `.exe`) and waits; `fast FILE` still opens the window.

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
