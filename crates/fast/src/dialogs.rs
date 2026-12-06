// SPDX-License-Identifier: AGPL-3.0-or-later
//! Dialogs: system ones (TaskDialog, ChooseFont, file dialogs) and the
//! Command Line window.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use fast_core::FontSpec;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use crate::{edition, theme};

pub fn message(owner: Option<HWND>, title: &str, text: &str) {
    unsafe {
        MessageBoxW(
            owner,
            &HSTRING::from(text),
            &HSTRING::from(title),
            MB_OK | MB_ICONINFORMATION,
        )
    };
}

pub fn error(owner: Option<HWND>, text: &str) {
    unsafe {
        MessageBoxW(
            owner,
            &HSTRING::from(text),
            w!("fast"),
            MB_OK | MB_ICONERROR,
        )
    };
}

/// Yes / No / Cancel, as Notepad asks before closing a changed file.
pub fn confirm_save(owner: HWND, name: &str) -> MESSAGEBOX_RESULT {
    let text = format!("Do you want to save changes to {name}?");
    unsafe {
        MessageBoxW(
            Some(owner),
            &HSTRING::from(text),
            w!("fast"),
            MB_YESNOCANCEL | MB_ICONWARNING,
        )
    }
}

struct Task<'a> {
    owner: HWND,
    title: &'a str,
    instruction: &'a str,
    content: &'a str,
    expanded: Option<&'a str>,
    footer: Option<&'a str>,
    buttons: &'a [(i32, &'a str)],
    common: TASKDIALOG_COMMON_BUTTON_FLAGS,
}

/// Returns the id of the pressed button.
fn task(t: Task) -> i32 {
    let title = HSTRING::from(t.title);
    let instr = HSTRING::from(t.instruction);
    let content = HSTRING::from(t.content);
    let expanded = t.expanded.map(HSTRING::from);
    let footer = t.footer.map(HSTRING::from);
    let labels: Vec<HSTRING> = t.buttons.iter().map(|b| HSTRING::from(b.1)).collect();
    let buttons: Vec<TASKDIALOG_BUTTON> = t
        .buttons
        .iter()
        .zip(&labels)
        .map(|(b, l)| TASKDIALOG_BUTTON {
            nButtonID: b.0,
            pszButtonText: PCWSTR(l.as_ptr()),
        })
        .collect();
    let mut cfg = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: t.owner,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION
            | TDF_POSITION_RELATIVE_TO_WINDOW
            | TDF_CALLBACK_TIMER,
        dwCommonButtons: t.common,
        pszWindowTitle: PCWSTR(title.as_ptr()),
        pszMainInstruction: PCWSTR(instr.as_ptr()),
        pszContent: PCWSTR(content.as_ptr()),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        pfCallback: Some(task_callback),
        ..Default::default()
    };
    cfg.Anonymous1.pszMainIcon = TD_INFORMATION_ICON;
    if let Some(e) = &expanded {
        cfg.pszExpandedInformation = PCWSTR(e.as_ptr());
        cfg.pszCollapsedControlText = w!("Details");
        cfg.pszExpandedControlText = w!("Hide details");
    }
    if let Some(f) = &footer {
        cfg.pszFooter = PCWSTR(f.as_ptr());
    }
    let mut pressed = 0;
    match task_dialog_indirect() {
        Some(f) => {
            let _ = unsafe {
                f(
                    &cfg,
                    &mut pressed,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
        }
        // Common Controls 5 (a binary without fast's manifest, such as a
        // test): a message box says the same.
        None => {
            let text = [t.instruction, t.content].join("\n\n");
            unsafe { MessageBoxW(Some(t.owner), &HSTRING::from(text), &title, MB_OK) };
        }
    }
    pressed
}

type TaskDialogIndirectFn = unsafe extern "system" fn(
    *const TASKDIALOGCONFIG,
    *mut i32,
    *mut i32,
    *mut windows::core::BOOL,
) -> windows::core::HRESULT;

/// TaskDialogIndirect exists only in Common Controls 6, which a binary
/// gets through its manifest: looked up when needed, so a binary without
/// one still starts.
fn task_dialog_indirect() -> Option<TaskDialogIndirectFn> {
    use windows::Win32::System::LibraryLoader::GetProcAddress;
    use windows::core::s;
    let m = unsafe { GetModuleHandleW(w!("comctl32.dll")) }.ok()?;
    let f = unsafe { GetProcAddress(m, s!("TaskDialogIndirect")) }?;
    Some(unsafe {
        std::mem::transmute::<unsafe extern "system" fn() -> isize, TaskDialogIndirectFn>(f)
    })
}

unsafe extern "system" fn task_callback(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    _: LPARAM,
    _: isize,
) -> windows::core::HRESULT {
    // comctl redraws the frame after creation, so apply again on the first timer ticks.
    let early_tick = msg == TDN_TIMER.0 as u32 && wp.0 < 600;
    if msg == TDN_CREATED.0 as u32 || msg == TDN_DIALOG_CONSTRUCTED.0 as u32 || early_tick {
        theme::apply_remembered(hwnd);
    }
    windows::core::HRESULT(0)
}

unsafe extern "system" fn font_hook(hwnd: HWND, msg: u32, _: WPARAM, _: LPARAM) -> usize {
    if msg == WM_INITDIALOG {
        theme::apply_remembered(hwnd);
    }
    0
}

/// A Pro feature was asked for in fast Community.
pub fn pro_gate(owner: HWND, feature: &str) {
    task(Task {
        owner,
        title: "fast",
        instruction: &format!("{feature} is part of fast Pro"),
        content: "This build is fast Community, free software under the GNU Affero General \
                  Public License. fast Pro adds the calc preview, KeePass databases in notes, \
                  the image editor, git time travel and single-file export.",
        expanded: None,
        footer: None,
        buttons: &[],
        common: TDCBF_CLOSE_BUTTON,
    });
}

pub struct AboutInfo {
    pub exe: String,
    pub profile: &'static str,
    pub config: String,
    pub env: Vec<String>,
    pub warnings: Vec<String>,
    /// Where windows are drawn.
    pub gpu: String,
}

pub const ABOUT_COMMAND_LINE: i32 = 1001;

/// Returns `true` when the user asked for the Command Line window.
pub fn about(owner: HWND, info: &AboutInfo) -> bool {
    let e = crate::ext::get();
    let content = match &e.license {
        Some(l) => format!("{}\n\n{}", e.about, (l.status)()),
        None => e.about.to_string(),
    };
    let mut details = format!(
        "Components\n{}\n\n\
         This window\n\
         Executable: {}\nProfile: {}\nConfig: {}\nEnvironment: {}\nDrawing: {}",
        e.components,
        info.exe,
        info.profile,
        info.config,
        if info.env.is_empty() {
            "no FAST_* variables".to_string()
        } else {
            info.env.join(", ")
        },
        info.gpu,
    );
    if !info.warnings.is_empty() {
        details.push_str("\n\nWarnings\n");
        details.push_str(&info.warnings.join("\n"));
    }
    task(Task {
        owner,
        title: "About fast",
        instruction: &format!("fast {} {}", edition(), fast_core::VERSION),
        content: &content,
        expanded: Some(&details),
        footer: Some("Full license texts: LICENSES folder of the source code."),
        buttons: &[(ABOUT_COMMAND_LINE, "Command line…")],
        common: TDCBF_OK_BUTTON,
    }) == ABOUT_COMMAND_LINE
}

const FILTER: PCWSTR = w!("Text files (*.txt)\0*.txt\0All files (*.*)\0*.*\0\0");

pub fn open_file(owner: HWND) -> Option<PathBuf> {
    let mut buf = vec![0u16; 4096];
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: FILTER,
        nFilterIndex: 2,
        lpstrFile: PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_EXPLORER,
        ..Default::default()
    };
    unsafe { GetOpenFileNameW(&mut ofn) }
        .as_bool()
        .then(|| from_buf(&buf))
}

fn from_buf(buf: &[u16]) -> PathBuf {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    PathBuf::from(String::from_utf16_lossy(&buf[..n]))
}

pub fn logfont(spec: &FontSpec, zoom: u16, dpi: u32) -> LOGFONTW {
    let px = spec.size_pt * zoom as f32 / 100.0 * dpi as f32 / 72.0;
    let mut lf = LOGFONTW {
        lfHeight: -(px.round() as i32).max(1),
        lfWeight: if spec.bold { 700 } else { 400 },
        lfItalic: spec.italic as u8,
        lfCharSet: DEFAULT_CHARSET,
        lfQuality: CLEARTYPE_QUALITY,
        ..Default::default()
    };
    for (d, s) in lf
        .lfFaceName
        .iter_mut()
        .zip(spec.family.encode_utf16().take(31))
    {
        *d = s;
    }
    lf
}

pub fn create_font(spec: &FontSpec, zoom: u16, dpi: u32) -> HFONT {
    let lf = logfont(spec, zoom, dpi);
    unsafe { CreateFontIndirectW(&lf) }
}

/// The system Font dialog.
pub fn choose_font(owner: HWND, spec: &FontSpec) -> Option<FontSpec> {
    let dpi = unsafe { GetDpiForWindow(owner) };
    let mut lf = logfont(spec, 100, dpi);
    let mut cf = CHOOSEFONTW {
        lStructSize: size_of::<CHOOSEFONTW>() as u32,
        hwndOwner: owner,
        lpLogFont: &mut lf,
        Flags: CF_INITTOLOGFONTSTRUCT | CF_NOVERTFONTS | CF_SCREENFONTS | CF_ENABLEHOOK,
        lpfnHook: Some(font_hook),
        ..Default::default()
    };
    if !unsafe { ChooseFontW(&mut cf) }.as_bool() {
        return None;
    }
    let n = lf.lfFaceName.iter().position(|&c| c == 0).unwrap_or(32);
    Some(FontSpec {
        family: String::from_utf16_lossy(&lf.lfFaceName[..n]),
        size_pt: cf.iPointSize as f32 / 10.0,
        bold: lf.lfWeight >= 600,
        italic: lf.lfItalic != 0,
    })
}

// ---------- Command Line window ----------

thread_local! {
    static CMD_HWND: Cell<usize> = const { Cell::new(0) };
    static CMD_EDIT: Cell<usize> = const { Cell::new(0) };
    static CMD_FONT: Cell<usize> = const { Cell::new(0) };
    static CMD_BRUSH: Cell<usize> = const { Cell::new(0) };
    static CMD_DARK: Cell<bool> = const { Cell::new(false) };
    static CMD_STANDALONE: Cell<bool> = const { Cell::new(false) };
}

const CMD_CLASS: PCWSTR = w!("fast.cmdline");

/// Help → Command Line. With `standalone`, runs its own message loop and
/// returns when the window closes (used for `--help` without a console).
pub fn command_line(owner: Option<HWND>, text: &str, dark: bool, standalone: bool) {
    unsafe {
        let existing = CMD_HWND.get();
        if existing != 0 {
            let _ = SetForegroundWindow(HWND(existing as _));
            return;
        }
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(cmd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
            lpszClassName: CMD_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc); // fails harmlessly when already registered
        CMD_DARK.set(dark);
        CMD_STANDALONE.set(standalone);
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CMD_CLASS,
            w!("Command Line — fast"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            0,
            0,
            owner,
            None,
            Some(hinst),
            None,
        ) else {
            return;
        };
        CMD_HWND.set(hwnd.0 as usize);
        let dpi = GetDpiForWindow(hwnd);
        let scale = |v: i32| v * dpi as i32 / 96;
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            scale(720),
            scale(600),
            SWP_NOMOVE | SWP_NOZORDER,
        );
        theme::apply_remembered(hwnd);
        theme::set_window_icon(hwnd);

        let edit = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("EDIT"),
            PCWSTR::null(),
            WS_CHILD
                | WS_VISIBLE
                | WS_VSCROLL
                | WS_HSCROLL
                | WINDOW_STYLE(
                    (ES_MULTILINE | ES_READONLY | ES_AUTOHSCROLL | ES_AUTOVSCROLL) as u32,
                ),
            0,
            0,
            0,
            0,
            Some(hwnd),
            None,
            Some(hinst),
            None,
        )
        .unwrap_or_default();
        CMD_EDIT.set(edit.0 as usize);
        theme::apply_control(edit, dark);
        let font = create_font(
            &FontSpec {
                family: "Consolas".into(),
                size_pt: 10.0,
                bold: false,
                italic: false,
            },
            100,
            dpi,
        );
        CMD_FONT.set(font.0 as usize);
        SendMessageW(
            edit,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
        let bg = if dark { 0x1e1e1e } else { 0xffffff };
        CMD_BRUSH.set(CreateSolidBrush(COLORREF(bg)).0 as usize);
        let body = fast_text::to_crlf(text);
        let _ = SetWindowTextW(edit, &HSTRING::from(body));
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let _ = MoveWindow(edit, 0, 0, rc.right, rc.bottom, true);
        let _ = ShowWindow(hwnd, SW_SHOW);

        if standalone {
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

extern "system" fn cmd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_SIZE => {
                let edit = CMD_EDIT.get();
                if edit != 0 {
                    let w = (lp.0 & 0xffff) as i32;
                    let h = ((lp.0 >> 16) & 0xffff) as i32;
                    let _ = MoveWindow(HWND(edit as _), 0, 0, w, h, true);
                }
                LRESULT(0)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
                let hdc = HDC(wp.0 as _);
                let dark = CMD_DARK.get();
                SetTextColor(hdc, COLORREF(if dark { 0xd4d4d4 } else { 0x000000 }));
                SetBkColor(hdc, COLORREF(if dark { 0x1e1e1e } else { 0xffffff }));
                LRESULT(CMD_BRUSH.get() as isize)
            }
            WM_DESTROY => {
                let _ = DeleteObject(HGDIOBJ(CMD_FONT.replace(0) as _));
                let _ = DeleteObject(HGDIOBJ(CMD_BRUSH.replace(0) as _));
                CMD_HWND.set(0);
                CMD_EDIT.set(0);
                if CMD_STANDALONE.get() {
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// File → Open Folder: the system folder picker.
pub fn pick_folder(owner: HWND) -> Option<PathBuf> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::{
        FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
    };
    unsafe {
        let d: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = d.GetOptions().ok()?;
        d.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
            .ok()?;
        d.Show(Some(owner)).ok()?;
        let item = d.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as _));
        path.map(PathBuf::from)
    }
}

/// File → Save As with the encoding and line endings to save in.
pub fn save_as(
    owner: HWND,
    suggested: Option<&Path>,
    encoding: fast_text::Encoding,
    line_ending: fast_text::LineEnding,
) -> Option<(
    PathBuf,
    fast_text::Encoding,
    fast_text::LineEnding,
    Option<&'static str>,
)> {
    use fast_text::{Encoding, LineEnding};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FileSaveDialog, IFileDialogCustomize, IFileSaveDialog, SIGDN_FILESYSPATH,
    };
    use windows::core::Interface;
    const ENC: u32 = 2;
    const EOL: u32 = 4;
    const ARC: u32 = 6;
    let kinds = fast_archive::kinds();
    unsafe {
        let d: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let types = [
            COMDLG_FILTERSPEC {
                pszName: w!("Text files (*.txt)"),
                pszSpec: w!("*.txt"),
            },
            COMDLG_FILTERSPEC {
                pszName: w!("All files (*.*)"),
                pszSpec: w!("*.*"),
            },
        ];
        let _ = d.SetFileTypes(&types);
        let _ = d.SetFileTypeIndex(
            if suggested.is_some_and(|p| p.extension().is_some_and(|e| e != "txt")) {
                2
            } else {
                1
            },
        );
        let _ = d.SetDefaultExtension(w!("txt"));
        if let Some(p) = suggested {
            // Start in the file's folder with its name filled in.
            if let Some(dir) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
                let item: Result<windows::Win32::UI::Shell::IShellItem, _> =
                    windows::Win32::UI::Shell::SHCreateItemFromParsingName(
                        &HSTRING::from(dir.as_os_str()),
                        None,
                    );
                if let Ok(item) = item {
                    let _ = d.SetFolder(&item);
                }
            }
            if let Some(name) = p.file_name() {
                let _ = d.SetFileName(&HSTRING::from(name));
            }
        }
        let c: IFileDialogCustomize = d.cast().ok()?;
        let _ = c.StartVisualGroup(1, w!("Encoding:"));
        let _ = c.AddComboBox(ENC);
        for (i, e) in Encoding::ALL.iter().enumerate() {
            let _ = c.AddControlItem(ENC, i as u32, &HSTRING::from(e.label()));
        }
        let cur = Encoding::ALL
            .iter()
            .position(|e| *e == encoding)
            .unwrap_or(0);
        let _ = c.SetSelectedControlItem(ENC, cur as u32);
        let _ = c.EndVisualGroup();
        let _ = c.StartVisualGroup(3, w!("Line endings:"));
        let _ = c.AddComboBox(EOL);
        let _ = c.AddControlItem(EOL, 0, &HSTRING::from(LineEnding::CrLf.label()));
        let _ = c.AddControlItem(EOL, 1, &HSTRING::from(LineEnding::Lf.label()));
        let _ = c.SetSelectedControlItem(EOL, (line_ending == LineEnding::Lf) as u32);
        let _ = c.EndVisualGroup();
        let _ = c.StartVisualGroup(5, w!("Archive:"));
        let _ = c.AddComboBox(ARC);
        let _ = c.AddControlItem(ARC, 0, w!("None"));
        for (i, k) in kinds.iter().enumerate() {
            let _ = c.AddControlItem(ARC, i as u32 + 1, &HSTRING::from(k.label));
        }
        let _ = c.SetSelectedControlItem(ARC, 0);
        let _ = c.EndVisualGroup();
        d.Show(Some(owner)).ok()?;
        let item = d.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as _));
        let enc = c
            .GetSelectedControlItem(ENC)
            .ok()
            .and_then(|i| Encoding::ALL.get(i as usize).copied())
            .unwrap_or(encoding);
        let eol = match c.GetSelectedControlItem(EOL) {
            Ok(1) => LineEnding::Lf,
            Ok(_) => LineEnding::CrLf,
            Err(_) => line_ending,
        };
        let archive = match c.GetSelectedControlItem(ARC) {
            Ok(i) if i > 0 => kinds.get(i as usize - 1).map(|k| k.ext),
            _ => None,
        };
        path.map(|p| (PathBuf::from(p), enc, eol, archive))
    }
}

/// The user's legacy ANSI code page as an encoding fast knows, if any.
pub fn legacy_encoding() -> Option<fast_text::Encoding> {
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IDEFAULTANSICODEPAGE};
    let mut buf = [0u16; 16];
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IDEFAULTANSICODEPAGE, Some(&mut buf)) };
    if n <= 1 {
        return None;
    }
    let s = String::from_utf16_lossy(&buf[..(n - 1) as usize]);
    s.trim()
        .parse::<u32>()
        .ok()
        .and_then(fast_text::Encoding::from_code_page)
}

/// A plain Save dialog. `filter`: "Name (*.ext)\0*.ext\0".
pub fn save_file(owner: HWND, suggested: &Path, filter: &str, ext: &str) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Controls::Dialogs::{
        GetSaveFileNameW, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    let mut buf = [0u16; 2048];
    // The dialog takes the folder separately; a path in the name is ignored.
    let name = suggested.file_name().unwrap_or_default();
    let dir: Vec<u16> = suggested
        .parent()
        .map(|d| d.as_os_str().encode_wide().chain([0]).collect())
        .unwrap_or_else(|| vec![0]);
    let s: Vec<u16> = name.encode_wide().collect();
    let n = s.len().min(buf.len() - 1);
    buf[..n].copy_from_slice(&s[..n]);
    let filter: Vec<u16> = filter.encode_utf16().chain([0, 0]).collect();
    let ext: Vec<u16> = ext.encode_utf16().chain([0]).collect();
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: windows::core::PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        lpstrDefExt: PCWSTR(ext.as_ptr()),
        lpstrInitialDir: PCWSTR(dir.as_ptr()),
        Flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    if !unsafe { GetSaveFileNameW(&mut ofn) }.as_bool() {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])))
}
