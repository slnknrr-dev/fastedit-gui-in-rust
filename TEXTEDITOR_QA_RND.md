# Testing a native Windows editor: research and design

**English** · [Русский](TEXTEDITOR_QA_RU_RND.md) · [ქართული](TEXTEDITOR_QA_KA_RND.md)

How fast is tested without a GUI test framework, and how to build such
tests for another native program. Lessons are in
[TEXTEDITOR_QA_XP.md](TEXTEDITOR_QA_XP.md).

## Layers

| Layer | What it proves | Where |
|---|---|---|
| Unit tests | logic is right | `cargo test --workspace`, every crate |
| Model tests | a fast structure behaves like a simple one | buffer vs `Vec` |
| Interop tests | files work in other programs, both ways | ignored tests + scripts |
| UI scenarios | the program does it, window and all | PowerShell + Win32 messages |
| Measurements | it is fast enough, and why | repaint loops, timing |

Each layer catches what the previous one cannot. Most bugs found late were
interop bugs.

## Unit and model tests

- Logic lives in crates without windows (`fast-text`, `fast-data`,
  `fast-hex`, `fast-archive`, `fast-core`); the window crate stays thin.
  This is what makes most of the program testable.
- **Model test**: 1500 random edits applied both to the block buffer and to
  a plain `Vec<u16>`; after each, lengths, lines and contents must match.
  A simple model beats a long list of hand-picked cases.
- **Round trips**: write → read must give the same value (JSON, TOML, YAML,
  XML ⇄ values, archives, notes formats).
- **Errors are tested with their positions** (line and column), not just
  "is an error".
- **Lexers**: tokens of one line, and the state carried to the next line
  (an unclosed comment must stay open, then close).

## Interop tests

The real programs are the specification:

- KeePassXC CLI creates databases, key files and entries; fast opens and
  edits them; the CLI reads fast's output back.
- CherryTree exports fast's files (four formats) to text from its command
  line; the export must match the original document's export.
- 7-Zip, WinRAR and `tar` create archives; fast edits entries; the tools
  test and extract the result.

These tests are `#[ignore]` and driven by environment variables (input,
output, password), so `cargo test` stays fast and offline.

## UI scenarios without a framework

Everything a user does is a Win32 message, so a script can do it:

- **Find windows**: `EnumWindows` by process id, then class and title;
  children by class and control id (`GetDlgCtrlID`).
- **Act**: `WM_COMMAND` with a menu id, `WM_SETTEXT` into a field,
  `WM_CHAR` for typing, `BM_CLICK` for buttons, `TVM_*` for trees,
  `CB_SETCURSEL` plus the notification for combo boxes.
- **Read**: `WM_GETTEXT`, window titles, status bar text, message box text.
- **See**: `PrintWindow` with `PW_RENDERFULLCONTENT` into a PNG, then look;
  compare pixels when color matters.
- **Files are the oracle**: after Save, read the file with another tool.

The scripts are PowerShell with a small C# helper (`Add-Type`).

## Hooks for testing

- Debug-only environment variables replace what tests must not touch:
  `FAST_TEST_PRO_SUBKEY` (a registry branch instead of the real one),
  `FAST_TEST_TODAY` (a date for trial expiry), `FAST_TEST_PRINT_PDF`
  (print to PDF without the dialog). Release builds ignore them.
- Inputs that a program normally asks for (passwords, file names) can be
  given through the same fields a user fills, so the hook is the UI itself.

## Measuring

- Release builds, fixed window size, a large real file.
- Synchronous repaints (`RedrawWindow` with `RDW_UPDATENOW`), several
  hundred times: repaint in place, scroll to new pages, scroll back.
- Compare against the previous version built from a separate worktree.
- Record memory (working set) next to time.
- Write down the machine; check that a "fast" result really draws
  (screenshot), because skipped frames look fast.

## Screenshots for documentation

A script builds a demo project (git history, modified files, archives,
notes) in a neutral path and captures each scene the same way. Personal
paths never reach the pictures; the demo folder is deleted afterwards.
