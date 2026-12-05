# A text editor in Rust for Windows: research and design

**English** · [Русский](TEXTEDITOR_RUST_RU_RND.md) · [ქართული](TEXTEDITOR_RUST_KA_RND.md)

How fast is built and why: the decisions, the alternatives that lost, and
the numbers behind them. Practical lessons and traps are in
[TEXTEDITOR_RUST_XP.md](TEXTEDITOR_RUST_XP.md); testing in
[TEXTEDITOR_QA_RND.md](TEXTEDITOR_QA_RND.md).

Numbers were measured on one laptop (Intel integrated GPU + RTX 3050,
Windows 11, release build, GNU toolchain). They show proportions, not
benchmarks.

## 1. Goal and constraints

- Start like Notepad: no runtime, no splash, a window in a few
  milliseconds; one executable.
- Behave like Notepad where users have habits: encodings and line
  endings kept, Find/Replace/Go To/Print, Ctrl+S never asks twice.
- Grow without slowing down: tabs, file tree, hex, preview, archives,
  plugins of a paid edition, all optional.
- Files of hundreds of megabytes on an ordinary machine.

## 2. Platform layer: plain Win32 through `windows-rs`

**Chosen:** a native Win32 window, Direct2D and DirectWrite for the client
area, standard controls where they fit (tree, status bar, dialogs),
`windows-rs` bindings.

**Rejected:**

- *A cross-platform GUI toolkit* (egui, iced, Slint): a second rendering
  stack, its own text input and accessibility, a larger binary, and the
  "native Notepad" feel lost.
- *A web view* (Tauri, WebView2): a runtime and a browser process for a
  text editor.
- *`winapi` crate*: unmaintained; `windows-rs` is generated from Microsoft
  metadata and covers Direct2D, DirectWrite, DXGI and the shell.

The cost is code: every dialog, every menu and the dark theme are written
by hand. In return the program starts instantly and looks like the system.

## 3. The text control: from EDIT to an own editor

The first version used the system EDIT control. It hit three walls:
selection color cannot change, it gets slow on large text (a hex dump had
to be limited to 256 KiB), and it has no hooks for highlighting.

**Chosen:** an own editor window drawn with Direct2D/DirectWrite that
**speaks the EDIT protocol**: `WM_SETTEXT`, `WM_GETTEXT`, `EM_GETSEL`,
`EM_REPLACESEL`, `EM_LINEFROMCHAR`, `WM_UNDO` and the rest, plus `EM_REDO`.
The rest of the program does not know the control was replaced; the
switch was one module.

Lesson worth generalizing: when replacing a component, keep its protocol.

## 4. Text storage

| Version | Model | 300 MB file: open | Keystroke |
|---|---|---|---|
| 1 | one `Vec<u16>` | 2.6 s | 146 ms |
| 2 | blocks of ~32K UTF-16 units, split after LF, prefix sums of lengths and line counts | 1.25 s | 2–17 ms |
| 3 | as 2, decoded straight into blocks on up to 8 threads | 0.48 s | same |

- An edit touches one block; a block over 2×target is split, neighbors
  are merged when small.
- UTF-8 can be cut into pieces at any `\n` byte: no UTF-8 sequence
  contains it, and CRLF stays whole. Each piece is validated and decoded
  on its own thread into its own block.
- Capacity is computed exactly before allocating: `shrink_to_fit` from
  several threads fought over the heap and gave memory back late.

**Rejected:** a rope crate. Blocks with prefix sums are a few hundred lines,
fit UTF-16 (which DirectWrite wants) and the EDIT protocol's character
offsets, and are easy to test against a plain `Vec` model.

## 5. Layout and painting

- **Lazy word wrap.** Unmeasured lines get an estimated height from their
  length; visible lines are measured before painting; scrolling to the
  caret measures one screen above it. Turning wrap on no longer lays out
  the whole file.
- **Layout cache.** `IDWriteTextLayout` per line, up to 1024, shifted on
  edits. Long lines (3000 characters): keystroke 45 → 16 ms.
- **Highlighting cache.** Each cached line remembers the lexer state it
  was colored with; repaints for the caret or scrolling do not run the
  lexer or touch drawing effects again.
- **Line-by-line lexers** with a small state carried to the next line
  (block comment, raw string with its `#` count, here-string). Simple,
  fast, restartable from any line.

## 6. GPU: a hypothesis that measurements corrected

The request was "text on the CPU by default, images on the GPU, an option
for text on the GPU". Measurements (300 repaints of a large Rust file):

| Mode | Repaint | New page |
|---|---|---|
| Before: Direct2D window target, `PRESENT_OPTIONS_NONE` | 16.6 ms | 21–29 ms |
| Window target, `PRESENT_OPTIONS_IMMEDIATELY`, highlighting cache | **2.5 ms** | **6.7 ms** |
| Software target (`--disable-gpu`) | 2.7 ms | 7.3 ms |
| Direct3D 11 + DXGI flip swap chain + `ID2D1DeviceContext` | ~17 ms | 25–31 ms |
| Lines cached as GPU bitmaps | 3.8 ms | 60 ms |

Findings:

- Direct2D already drew on the GPU. The 16.6 ms were the wait for vertical
  sync, not work.
- Text layout (DirectWrite) and lexing are CPU work in every mode; the gain
  came from not redoing them.
- A flip-model swap chain is paced by the compositor: frames at the refresh
  rate. Useful for choosing a GPU (integrated to save power), not for
  speed. On an Optimus laptop the discrete GPU is slower: the frame is
  copied to the integrated one.
- One bitmap per line costs more than drawing the text again.

So the switches became: default — window targets without vsync;
`--disable-gpu` — software; `--enable-gpu`, `--enable-gpu-igpu`,
`--disable-gpu-igpu` — the Direct3D 11 path on a chosen adapter.

## 7. Two editions in two repositories

- The editor is a library crate `fast`; an edition is a binary that calls
  `fast::main(&Extensions)`.
- `ext.rs` defines the extension points: features (views over the editor,
  panes next to it), export, license hooks, image conversion, archive
  providers. The core knows nothing about the paid edition.
- The paid edition is a fork that **only adds files** and changes the root
  `Cargo.toml`; merging the public core never conflicts. A shared file
  that both sides edit (the README) is left to the core; the product page
  is a separate file.
- Licensing: AGPL for the core, a commercial license for the additions;
  keys are Ed25519-signed and checked offline (licensee, number, last day
  of free updates); a 30-day trial.

## 8. Archives as folders

- A file inside an archive has a path through it:
  `C:\src\app.zip\docs\readme.md`. Open and Save take such paths; nothing
  else in the editor changed.
- `split` finds the first existing archive file in the path; providers
  list, read and write. ZIP and tar are built in; 7z and RAR go through
  installed 7-Zip and WinRAR in the paid edition.
- Writing ZIP copies other entries compressed as they are and writes the
  result next to the archive before replacing it.
- Caches: the index per archive version (size and time), entries read
  lately (up to 64 MB), a `.tar.gz` unpacked once into a temporary file.

## 9. Commands without a window

`fast check | parse | convert | verify` share the editor's lexers and an
own data layer (JSON with positions in errors, TOML, YAML, strict XML,
forgiving HTML, paths `a>b>0>c`, CSS selectors).

Whether a shell waits for a program is decided by the PE subsystem flag,
not by the program, so there are two executables with one role each:

- **fastw.exe**, the window, does all the work and works alone. A command
  in it gets a window of its own: a form for what is missing, progress, the
  result.
- **fast.exe**, the console, has no commands. It reads (does not run) the
  candidate fastw.exe: not itself by file id, a window program by its PE
  header, fast's manifest in a `.fastapi` section, the same protocol; then
  runs `fastw --embed` over two pipes. A command reports through a small
  vocabulary (title, progress, form, confirm, data, message, wrote) that
  the window draws as forms and the console as stderr, stdout and prompts.
- Loading fastw.exe with `LoadLibrary` and calling into it was rejected:
  Windows does not run an executable's start-up when it is loaded as a
  library, and Rust's runtime depends on it. A process and a protocol give
  the same split with isolation.
- fast.exe's manifest sets `consoleAllocationPolicy = detached` (Windows 11
  24H2): started from Explorer it gets no console and hands over to the
  window. Such a process does not inherit the terminal's console by itself
  either; `AllocConsoleWithOptions(DEFAULT)` takes what the parent meant.

## 10. Open questions

- Input method editors: the composition window is not positioned yet.
- Highlighting of CSS and JavaScript inside HTML.
- Edits far above the view recompute line tops to the end (about 5 ms for
  5 million lines).
- The first paint can take up to 2 s on a cold DirectWrite cache.
