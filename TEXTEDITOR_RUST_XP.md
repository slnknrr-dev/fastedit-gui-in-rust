# A text editor in Rust for Windows: experience

**English** · [Русский](TEXTEDITOR_RUST_RU_XP.md) · [ქართული](TEXTEDITOR_RUST_KA_XP.md)

What worked, what bit, and how to do it next time. The design and the
reasons are in [TEXTEDITOR_RUST_RND.md](TEXTEDITOR_RUST_RND.md).

## Target systems

| | Windows 10 (1809+) | Windows 11 |
|---|---|---|
| The editor, tabs, tree, hex, archives, commands | ✓ | ✓ |
| Dark title bar | ✓ (`DWMWA_USE_IMMERSIVE_DARK_MODE`) | ✓ |
| Title bar and border colors, square or round corners | | ✓ (22000+) |
| Direct3D 11 path with a chosen GPU | ✓ (DXGI 1.6) | ✓ |

64-bit only. Per-monitor DPI awareness v2 is set at start; every size is in
DIPs and converted where Win32 wants pixels.

## Toolchain

- **MSVC** is the default target and needs the Build Tools.
- **GNU** works without Visual Studio, with conditions:
  - `windows-rs` links through `raw-dylib`, which needs `dlltool` and `as`.
    The MinGW that rustup ships lacks `as`: install a full one (WinLibs)
    and put it on `PATH`.
  - In Git Bash `link` is the coreutils `link`: run cargo from PowerShell
    or cmd.
  - `ld` warns ".rsrc merge failure: multiple non-default manifests": the
    standard library brings its own manifest. Ours comes first and wins
    (common controls 6, so TaskDialog works); the warning is harmless.
- `cargo build --workspace` with two binaries of the same name (two
  editions are both `fast.exe`) overwrites one with the other: build the
  default member only.

## Win32 from Rust: traps

1. **A constant out of scope turns a `match` arm into a catch-all.**
   `EM_SETSEL => …` without the import is a binding that matches every
   message. Put `#![deny(unreachable_patterns)]` at the crate root; it
   turns the silent bug into a compile error. `EM_*` live in
   `Win32::UI::Controls`, `MK_*` in `Win32::System::SystemServices`.
2. **An empty slice is a dangling pointer.** Passing an empty `Vec` to a
   Win32 function gives it a non-null pointer with length 0; `DrawTextW`
   with `DT_END_ELLIPSIS` reads it and crashes. Do not draw empty strings;
   give buffers a terminating NUL.
3. **`FindText`/`ReplaceText` hooks must return TRUE on `WM_INITDIALOG`**,
   or the dialog is created hidden.
4. **TaskDialog recolors its frame after creation**: apply DWM colors again
   on a short `TDN_TIMER`.
5. **`GetACP` lies** under a UTF-8 manifest (it says 65001). The user's
   legacy code page comes from `GetLocaleInfoEx(LOCALE_IDEFAULTANSICODEPAGE)`.
6. **`RefCell` and synchronous notifications.** Tree messages such as
   `TVM_EXPAND` send notifications back before returning; handlers must
   tolerate a state that is already borrowed.
7. **Win32 strings are UTF-16.** Keep the text model in UTF-16 too: offsets
   match DirectWrite and the EDIT protocol without conversion.
8. **A loop that may not advance will hang on foreign text.** A lexer took
   `$` as the start of an identifier but its loop did not consume it. Any
   "while it looks like X" loop must guarantee progress.
9. **Dark menus** need undocumented `uxtheme` ordinals (133, 135, 136) and
   owner drawing of the menu bar (`WM_UAHDRAWMENU`). System dialogs stay
   light; say so instead of fighting them.

## Performance: what paid off

- Measure before optimizing the obvious: the slowest frame was waiting for
  vsync, not drawing.
- Cache by the input that matters (the lexer state at a line's start), not
  by time.
- Split work at boundaries the format guarantees (a `\n` byte in UTF-8).
- Compute capacities before allocating on many threads.
- Keep GPU resources few: a bitmap per line was slower than drawing.

## Formats and interop

- **Write your own parser when you need positions in errors** (JSON, XML)
  or a lenient mode (JSONC, browser-like HTML); use a crate when the
  format is large and the crate is good (TOML, YAML, SQLite, 7z).
- **Test against the real program, both ways.** Files written by fast were
  opened by KeePassXC, CherryTree, 7-Zip and tar, and files written by them
  by fast. This found what unit tests could not: ZIP entry names with
  backslashes (written by PowerShell 5) and RAR's `-p-` switch, which
  encrypts an added file instead of "not asking for a password".
- **External tools without a console window**: `CREATE_NO_WINDOW`, stdin
  closed (a password prompt must fail, not wait), the first non-empty
  stderr line as the error.

## Console and GUI in one program

A GUI-subsystem executable can attach to its parent console and print, but
the shell does not wait for it and loses its exit code. Ship a small
console-subsystem companion named `<app>.com` next to `<app>.exe`: command
lookup finds `.com` first in cmd and PowerShell, it runs commands and starts
the window program for everything else.

## Security in memory

Keep secrets as the hashes a format needs, not as passwords; wrap keys and
decrypted buffers in `zeroize::Zeroizing`; wipe the decrypted document on
drop. Text shown in Win32 controls is outside that reach: say so.
