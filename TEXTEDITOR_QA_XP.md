# Testing a native Windows editor: experience

**English** · [Русский](TEXTEDITOR_QA_RU_XP.md) · [ქართული](TEXTEDITOR_QA_KA_XP.md)

Lessons from testing fast. The approach is in
[TEXTEDITOR_QA_RND.md](TEXTEDITOR_QA_RND.md).

## Tests that lie

1. **A running instance keeps the old executable.** If a test leaves the
   program open, the next build cannot replace the file, and the next
   test runs the old binary while everything "passes". Always kill the
   process in `finally`, and check the build actually linked.
2. **A chain with `;` continues after failure.** "test; commit; merge"
   committed and merged a broken state once. Gate the commit on the test
   result.
3. **A frame that is very fast may not be drawn.** Confirm a surprising
   measurement with a screenshot.
4. **A debug-only hook that did not take effect writes to the real
   system.** A trial start appeared in the user's registry during tests.
   After a test session, check that the real locations are untouched.

## Driving Windows from scripts

- **Use the W functions.** .NET `DllImport` of `SendMessage` without
  `CharSet` calls `SendMessageA`: non-ASCII characters in `WM_CHAR` are cut
  to one byte.
- **A multi-line EDIT does not send `EN_CHANGE` on `WM_SETTEXT`**: use
  `EM_REPLACESEL` to simulate typing.
- **System dialogs are localized**: find them by class (`#32770`) and
  control id, not by title.
- **The file name in the Save dialog** is an `Edit` with id 1001 inside a
  combo box; the Save button has id 1 (`BM_CLICK`). Custom combo boxes of
  `IFileDialogCustomize` react to `CB_SETCURSEL` followed by
  `CBN_SELCHANGE` and `CBN_SELENDOK`.
- **A dialog may appear before the main window** (a password prompt): wait
  for any window of the process, then for the one you need.
- **Console windows belong to the client process**: look for
  `ConsoleWindowClass` under `cmd.exe`, not under `conhost.exe`. Start
  conhost through ShellExecute to get its own window.
- **The print dialog of Windows 11 is another process** and cannot be
  driven; test layout through a print-to-PDF hook instead.

## Shells and encodings

- **PowerShell 5 reads a script without a BOM in the ANSI code page**, and
  `Get-Content` without `-Encoding` does the same: UTF-8 test data turns
  into mojibake. Save scripts with a BOM, read with `-Encoding utf8`.
- **Native command warnings on stderr** become errors under
  `$ErrorActionPreference = 'Stop'` with redirection; silence them at the
  source (for git: `-c core.autocrlf=false`).
- **`tar` in Git Bash is MSYS tar**, which reads `C:` as a host name. Run
  Windows tools from PowerShell or cmd.
- **`%errorlevel%` in one cmd line** is expanded before the line runs; check
  exit codes from PowerShell (`$LASTEXITCODE`).
- **cmd may not search the current folder** (`NoDefaultCurrentDirectoryInExePath`);
  put test executables on `PATH`.

## Interop findings

- Files that pass your own round trip can still be wrong for others:
  only the other program can say. Every interop test found something.
- Test the other program's files that you did not create yourself:
  archives made by Windows tools, databases made by another manager.
- Keep the interop inputs small and deterministic, and generate them in
  the test, so the test can be repeated anywhere the tools are installed.

## Measuring

- Measure the old version the same way before claiming a gain.
- Report what the numbers do not show (vsync, compositor pacing,
  frames queued on the GPU).
- Keep the scripts; rerun them after any change to drawing.
