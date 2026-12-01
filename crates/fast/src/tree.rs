// SPDX-License-Identifier: AGPL-3.0-or-later
//! File tree pane: a native TreeView with a modified-date filter and git status.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use fast_tree::{DateFilter, Git, Status};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, HBRUSH, HDC, HFONT, SetBkColor, SetTextColor,
};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SystemParametersInfoForDpi};
use windows::Win32::UI::Shell::{
    SHFILEINFOW, SHGFI_SMALLICON, SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
    ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use crate::theme;

/// Sent to the parent as WM_COMMAND ids.
pub const CMD_OPEN: u16 = 600;
pub const CMD_NEW_WINDOW: u16 = 601;
pub const CMD_HISTORY: u16 = 602;

const ID_TREE: i32 = 10;
const ID_FROM: i32 = 11;
const ID_TO: i32 = 12;

struct Node {
    path: PathBuf,
    is_dir: bool,
    loaded: bool,
    status: Option<Status>,
}

struct Tree {
    pane: HWND,
    tv: HWND,
    title: HWND,
    from: HWND,
    to: HWND,
    labels: [HWND; 2],
    font: HFONT,
    brush: HBRUSH,
    root: Option<PathBuf>,
    git: Option<Git>,
    nodes: Vec<Node>,
    filter: DateFilter,
    matches: HashMap<PathBuf, bool>,
    icons: HashMap<String, i32>,
    request: Option<PathBuf>,
    fg: u32,
    bg: u32,
    dark: bool,
    quiet: bool,
    /// A reload is already waiting in the message queue.
    reload_posted: bool,
}

/// Posted to the pane to reload the tree outside of a notification.
const WM_RELOAD: u32 = WM_APP + 1;

thread_local! {
    static TREE: RefCell<Option<Tree>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Tree) -> R) -> Option<R> {
    TREE.with(|t| t.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn send(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe { SendMessageW(h, msg, Some(WPARAM(wp)), Some(LPARAM(lp))).0 }
}

fn colorref(rgb: u32) -> COLORREF {
    COLORREF(((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 0xff))
}

fn status_color(st: Status, dark: bool) -> u32 {
    match (st, dark) {
        (Status::Modified, false) => 0x9a6700,
        (Status::Modified, true) => 0xe2c08d,
        (Status::Added | Status::Untracked, false) => 0x1a7f37,
        (Status::Added | Status::Untracked, true) => 0x73c991,
        (Status::Deleted | Status::Conflict, false) => 0xcf222e,
        (Status::Deleted | Status::Conflict, true) => 0xf48771,
        (Status::Ignored, false) => 0x8c959f,
        (Status::Ignored, true) => 0x6e7681,
    }
}

impl Tree {
    fn icon(&mut self, path: &Path, is_dir: bool) -> i32 {
        let key = if is_dir {
            "<dir>".to_string()
        } else {
            path.extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default()
        };
        if let Some(&i) = self.icons.get(&key) {
            return i;
        }
        let mut sfi = SHFILEINFOW::default();
        let attrs = if is_dir {
            FILE_ATTRIBUTE_DIRECTORY
        } else {
            FILE_ATTRIBUTE_NORMAL
        };
        let name = HSTRING::from(
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        );
        unsafe {
            SHGetFileInfoW(
                &name,
                attrs,
                Some(&mut sfi),
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES,
            )
        };
        self.icons.insert(key, sfi.iIcon);
        sfi.iIcon
    }

    fn insert(&mut self, parent: HTREEITEM, name: &str, node: Node) -> HTREEITEM {
        // An archive keeps its own icon although it opens like a folder.
        let icon = self.icon(
            &node.path,
            node.is_dir && !fast_archive::is_archive(&node.path),
        );
        let is_dir = node.is_dir;
        self.nodes.push(node);
        let mut text: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let ins = TVINSERTSTRUCTW {
            hParent: parent,
            hInsertAfter: TVI_LAST,
            Anonymous: TVINSERTSTRUCTW_0 {
                item: TVITEMW {
                    mask: TVIF_TEXT | TVIF_PARAM | TVIF_IMAGE | TVIF_SELECTEDIMAGE | TVIF_CHILDREN,
                    pszText: PWSTR(text.as_mut_ptr()),
                    iImage: icon,
                    iSelectedImage: icon,
                    cChildren: TVITEMEXW_CHILDREN(is_dir as i32),
                    lParam: LPARAM(self.nodes.len() as isize - 1),
                    ..Default::default()
                },
            },
        };
        HTREEITEM(send(self.tv, TVM_INSERTITEMW, 0, &ins as *const _ as isize))
    }

    fn visible(&mut self, e: &fast_tree::Entry) -> bool {
        if !self.filter.is_active() {
            return true;
        }
        if !e.is_dir {
            return e.modified.is_some_and(|m| self.filter.matches(m));
        }
        // Inside archives the filter applies to files only.
        if fast_archive::children(&e.path).is_some() {
            return true;
        }
        if let Some(&v) = self.matches.get(&e.path) {
            return v;
        }
        let git = self.git.clone();
        let skip = |p: &Path| git.as_ref().and_then(|g| g.status(p, true)) == Some(Status::Ignored);
        let mut budget = 20_000;
        let v = !skip(&e.path) && fast_tree::has_match(&e.path, &self.filter, &skip, &mut budget);
        self.matches.insert(e.path.clone(), v);
        v
    }

    fn load(&mut self, item: HTREEITEM, dir: &Path) {
        // A folder, an archive, or a folder inside an archive.
        let entries: Vec<fast_tree::Entry> = match fast_archive::children(dir) {
            Some(r) => r
                .unwrap_or_default()
                .into_iter()
                .map(|c| fast_tree::Entry {
                    name: c.name,
                    path: c.path,
                    is_dir: c.is_dir,
                    modified: c.modified,
                })
                .collect(),
            None => fast_tree::list_dir(dir).unwrap_or_default(),
        };
        let mut any = false;
        for e in entries {
            if !self.visible(&e) {
                continue;
            }
            let status = self.git.as_ref().and_then(|g| g.status(&e.path, e.is_dir));
            // An archive opens like a folder.
            let is_dir = e.is_dir || fast_archive::is_archive(&e.path);
            self.insert(
                item,
                &e.name,
                Node {
                    path: e.path,
                    is_dir: is_dir,
                    loaded: false,
                    status,
                },
            );
            any = true;
        }
        if !any && item != TVI_ROOT {
            let it = TVITEMW {
                mask: TVIF_CHILDREN,
                hItem: item,
                cChildren: TVITEMEXW_CHILDREN(0),
                ..Default::default()
            };
            send(self.tv, TVM_SETITEMW, 0, &it as *const _ as isize);
        }
    }

    fn node_of(&self, item: HTREEITEM) -> Option<usize> {
        let mut it = TVITEMW {
            mask: TVIF_PARAM,
            hItem: item,
            ..Default::default()
        };
        if send(self.tv, TVM_GETITEMW, 0, &mut it as *mut _ as isize) == 0 {
            return None;
        }
        Some(it.lParam.0 as usize)
    }

    fn ensure_loaded(&mut self, item: HTREEITEM) {
        let Some(i) = self.node_of(item) else { return };
        if self.nodes[i].is_dir && !self.nodes[i].loaded {
            self.nodes[i].loaded = true;
            let p = self.nodes[i].path.clone();
            self.load(item, &p);
        }
    }

    fn reload(&mut self) {
        self.quiet = true;
        send(self.tv, TVM_DELETEITEM, 0, TVI_ROOT.0);
        self.quiet = false;
        self.nodes.clear();
        self.matches.clear();
        let Some(root) = self.root.clone() else {
            let _ = unsafe { SetWindowTextW(self.title, w!("No folder")) };
            return;
        };
        self.git = if crate::ext::enabled("git") {
            fast_tree::find_root(&root).and_then(|r| Git::load(&r))
        } else {
            None
        };
        // Two levels ("repo/branch-folder") say more than the last folder name alone.
        let tail: Vec<String> = root
            .components()
            .rev()
            .take(2)
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        let name = tail.into_iter().rev().collect::<Vec<_>>().join("\\");
        let title = match self.git.as_ref().and_then(|g| g.branch.clone()) {
            Some(b) => format!("{name}  ·  {b}"),
            None => name,
        };
        let _ = unsafe { SetWindowTextW(self.title, &HSTRING::from(title)) };
        self.load(TVI_ROOT, &root);
    }

    fn children(&self, parent: HTREEITEM) -> Vec<HTREEITEM> {
        let mut out = Vec::new();
        let first = if parent == TVI_ROOT {
            TVGN_ROOT
        } else {
            TVGN_CHILD
        };
        let mut it = HTREEITEM(send(
            self.tv,
            TVM_GETNEXTITEM,
            first as usize,
            if parent == TVI_ROOT { 0 } else { parent.0 },
        ));
        while it.0 != 0 {
            out.push(it);
            it = HTREEITEM(send(self.tv, TVM_GETNEXTITEM, TVGN_NEXT as usize, it.0));
        }
        out
    }

    fn reveal(&mut self, path: &Path) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let Ok(rel) = path.strip_prefix(&root) else {
            return;
        };
        let mut parent = TVI_ROOT;
        let mut cur = root.clone();
        let comps: Vec<_> = rel.components().collect();
        for (k, c) in comps.iter().enumerate() {
            cur.push(c);
            let found = self
                .children(parent)
                .into_iter()
                .find(|&it| self.node_of(it).is_some_and(|i| self.nodes[i].path == cur));
            let Some(it) = found else { return };
            if k + 1 < comps.len() {
                self.ensure_loaded(it);
                self.quiet = true;
                send(self.tv, TVM_EXPAND, TVE_EXPAND.0 as usize, it.0);
                self.quiet = false;
                parent = it;
            } else {
                self.quiet = true;
                send(self.tv, TVM_SELECTITEM, TVGN_CARET as usize, it.0);
                send(self.tv, TVM_ENSUREVISIBLE, 0, it.0);
                self.quiet = false;
            }
        }
    }

    fn read_filter(&mut self) {
        let read = |h: HWND| {
            let mut st = SYSTEMTIME::default();
            let r = send(h, DTM_GETSYSTEMTIME, 0, &mut st as *mut _ as isize);
            (r == GDT_VALID.0 as isize).then_some(st)
        };
        self.filter = DateFilter {
            from: read(self.from)
                .map(|s| fast_tree::date(s.wYear as i32, s.wMonth as u32, s.wDay as u32)),
            to: read(self.to).map(|s| {
                fast_tree::date(s.wYear as i32, s.wMonth as u32, s.wDay as u32)
                    + std::time::Duration::from_secs(86_399)
            }),
        };
    }

    fn layout(&self) {
        let mut rc = RECT::default();
        let _ = unsafe { GetClientRect(self.pane, &mut rc) };
        let dpi = unsafe { GetDpiForWindow(self.pane) }.max(96) as i32;
        let s = |v: i32| v * dpi / 96;
        let w = rc.right;
        unsafe {
            let _ = MoveWindow(self.title, s(8), s(6), w - s(16), s(20), true);
            let _ = MoveWindow(self.labels[0], s(8), s(34), s(40), s(20), true);
            let _ = MoveWindow(self.from, s(48), s(30), w - s(56), s(24), true);
            let _ = MoveWindow(self.labels[1], s(8), s(62), s(40), s(20), true);
            let _ = MoveWindow(self.to, s(48), s(58), w - s(56), s(24), true);
            let top = s(88);
            let _ = MoveWindow(self.tv, 0, top, w, (rc.bottom - top).max(0), true);
        }
    }

    fn selected(&self) -> Option<usize> {
        let it = HTREEITEM(send(self.tv, TVM_GETNEXTITEM, TVGN_CARET as usize, 0));
        if it.0 == 0 { None } else { self.node_of(it) }
    }

    fn context_menu(&mut self) {
        // Select the item under the cursor first, as Explorer does.
        let mut pt = POINT::default();
        let _ = unsafe { GetCursorPos(&mut pt) };
        let mut local = pt;
        let _ = unsafe { windows::Win32::Graphics::Gdi::ScreenToClient(self.tv, &mut local) };
        let mut hit = TVHITTESTINFO {
            pt: local,
            ..Default::default()
        };
        let it = HTREEITEM(send(self.tv, TVM_HITTEST, 0, &mut hit as *mut _ as isize));
        if it.0 != 0 {
            self.quiet = true;
            send(self.tv, TVM_SELECTITEM, TVGN_CARET as usize, it.0);
            self.quiet = false;
        }
        let node = self
            .selected()
            .map(|i| (self.nodes[i].path.clone(), self.nodes[i].is_dir));
        unsafe {
            let Ok(m) = CreatePopupMenu() else { return };
            let file = node.as_ref().is_some_and(|n| !n.1);
            let add = |id: usize, text: PCWSTR, on: bool| {
                let _ = AppendMenuW(
                    m,
                    if on { MF_STRING } else { MF_STRING | MF_GRAYED },
                    id,
                    text,
                );
            };
            add(1, w!("&Open"), file);
            add(2, w!("Open in New &Window"), file);
            add(3, w!("Show in &Explorer"), node.is_some());
            add(4, w!("&Copy Path"), node.is_some());
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
            add(5, w!("&Refresh"), true);
            let pro = crate::ext::feature(fast_core::Mode::TimeTravel).is_some();
            let hist = if pro {
                w!("Git &History")
            } else {
                w!("Git &History (Pro)")
            };
            add(6, hist, node.is_some() && self.git.is_some());
            let cmd = TrackPopupMenu(
                m,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                None,
                self.pane,
                None,
            )
            .0;
            let _ = DestroyMenu(m);
            let parent = GetParent(self.pane).unwrap_or_default();
            let post = |id: u16| {
                let _ = PostMessageW(Some(parent), WM_COMMAND, WPARAM(id as usize), LPARAM(0));
            };
            match (cmd, node) {
                (1, Some((p, _))) => {
                    self.request = Some(p);
                    post(CMD_OPEN);
                }
                (2, Some((p, _))) => {
                    self.request = Some(p);
                    post(CMD_NEW_WINDOW);
                }
                (3, Some((p, _))) => {
                    let args = HSTRING::from(format!("/select,\"{}\"", p.display()));
                    ShellExecuteW(
                        None,
                        w!("open"),
                        w!("explorer.exe"),
                        &args,
                        PCWSTR::null(),
                        SW_SHOWNORMAL,
                    );
                }
                (4, Some((p, _))) => copy_text(self.pane, &p.display().to_string()),
                (5, _) => {
                    self.reload();
                    if let Some(r) = &self.request {
                        let r = r.clone();
                        self.reveal(&r);
                    }
                }
                (6, _) => post(CMD_HISTORY),
                _ => {}
            }
        }
    }
}

fn copy_text(owner: HWND, s: &str) {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    let data: Vec<u16> = s.encode_utf16().chain(Some(0)).collect();
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2) {
            let p = GlobalLock(mem) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
                let _ = GlobalUnlock(mem);
                let _ = SetClipboardData(
                    windows::Win32::System::Ole::CF_UNICODETEXT.0 as u32,
                    Some(HANDLE(mem.0)),
                );
            }
        }
        let _ = CloseClipboard();
    }
}

extern "system" fn pane_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_SIZE => {
                with(|t| t.layout());
                LRESULT(0)
            }
            WM_CTLCOLORSTATIC => {
                let r = with(|t| {
                    let hdc = HDC(wp.0 as _);
                    SetTextColor(hdc, colorref(t.fg));
                    SetBkColor(hdc, colorref(t.bg));
                    t.brush.0 as isize
                });
                LRESULT(r.unwrap_or(0))
            }
            WM_ERASEBKGND => {
                let r = with(|t| {
                    let mut rc = RECT::default();
                    let _ = GetClientRect(hwnd, &mut rc);
                    windows::Win32::Graphics::Gdi::FillRect(HDC(wp.0 as _), &rc, t.brush);
                });
                LRESULT(r.is_some() as isize)
            }
            WM_NOTIFY => {
                let hdr = &*(lp.0 as *const NMHDR);
                match hdr.code {
                    TVN_ITEMEXPANDINGW => {
                        let nm = &*(lp.0 as *const NMTREEVIEWW);
                        if nm.action == TVE_EXPAND {
                            with(|t| t.ensure_loaded(nm.itemNew.hItem));
                        }
                        LRESULT(0)
                    }
                    TVN_SELCHANGEDW => {
                        let nm = &*(lp.0 as *const NMTREEVIEWW);
                        let by_mouse = nm.action.0 == 1; // TVC_BYMOUSE
                        let item = nm.itemNew.hItem;
                        let post = with(|t| {
                            if t.quiet || !by_mouse {
                                return false;
                            }
                            let Some(i) = t.node_of(item) else {
                                return false;
                            };
                            if t.nodes[i].is_dir {
                                send(t.tv, TVM_EXPAND, TVE_TOGGLE.0 as usize, item.0);
                                false
                            } else {
                                t.request = Some(t.nodes[i].path.clone());
                                true
                            }
                        });
                        if post == Some(true) {
                            if let Ok(parent) = GetParent(hwnd) {
                                let _ = PostMessageW(
                                    Some(parent),
                                    WM_COMMAND,
                                    WPARAM(CMD_OPEN as usize),
                                    LPARAM(0),
                                );
                            }
                        }
                        LRESULT(0)
                    }
                    TVN_KEYDOWN => {
                        let nm = &*(lp.0 as *const NMTVKEYDOWN);
                        if nm.wVKey == 0x0d {
                            let open = with(|t| {
                                let i = t.selected()?;
                                (!t.nodes[i].is_dir)
                                    .then(|| t.request = Some(t.nodes[i].path.clone()))
                            });
                            if open.flatten().is_some() {
                                if let Ok(parent) = GetParent(hwnd) {
                                    let _ = PostMessageW(
                                        Some(parent),
                                        WM_COMMAND,
                                        WPARAM(CMD_OPEN as usize),
                                        LPARAM(0),
                                    );
                                }
                            }
                            return LRESULT(1);
                        }
                        LRESULT(0)
                    }
                    NM_RCLICK => {
                        with(|t| t.context_menu());
                        LRESULT(1)
                    }
                    NM_CUSTOMDRAW if hdr.idFrom == ID_TREE as usize => {
                        let cd = &mut *(lp.0 as *mut NMTVCUSTOMDRAW);
                        if cd.nmcd.dwDrawStage == CDDS_PREPAINT {
                            return LRESULT(CDRF_NOTIFYITEMDRAW as isize);
                        }
                        if cd.nmcd.dwDrawStage == CDDS_ITEMPREPAINT {
                            let selected = (cd.nmcd.uItemState.0 & CDIS_SELECTED.0) != 0;
                            let color = with(|t| {
                                let st = t.nodes.get(cd.nmcd.lItemlParam.0 as usize)?.status?;
                                Some(status_color(st, t.dark))
                            })
                            .flatten();
                            if let (Some(c), false) = (color, selected) {
                                cd.clrText = colorref(c);
                            }
                        }
                        LRESULT(0)
                    }
                    DTN_DATETIMECHANGE => {
                        // Only note the change here: reloading runs git and the shell,
                        // which should not happen inside the date picker's notification.
                        // Several changes in a row collapse into one reload.
                        let first = with(|t| !std::mem::replace(&mut t.reload_posted, true));
                        if first == Some(true) {
                            let _ = PostMessageW(Some(hwnd), WM_RELOAD, WPARAM(0), LPARAM(0));
                        }
                        LRESULT(0)
                    }
                    _ => DefWindowProcW(hwnd, msg, wp, lp),
                }
            }
            WM_RELOAD => {
                with(|t| {
                    t.reload_posted = false;
                    t.read_filter();
                    t.reload();
                    if let Some(r) = t.request.clone() {
                        t.reveal(&r);
                    }
                });
                LRESULT(0)
            }
            WM_DESTROY => {
                if let Some(t) = TREE.with(|t| t.borrow_mut().take()) {
                    let _ = DeleteObject(t.font.into());
                    let _ = DeleteObject(t.brush.into());
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

// ---------- public API ----------

pub fn create(parent: HWND) -> HWND {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = w!("fast.tree");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(pane_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let Ok(pane) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN,
            0,
            0,
            0,
            0,
            Some(parent),
            None,
            Some(hinst),
            None,
        ) else {
            return HWND::default();
        };
        let child = |class: PCWSTR, text: PCWSTR, style: WINDOW_STYLE, id: i32| {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                text,
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                0,
                0,
                Some(pane),
                Some(HMENU(id as isize as _)),
                Some(hinst),
                None,
            )
            .unwrap_or_default()
        };
        let title = child(
            w!("STATIC"),
            w!(""),
            WINDOW_STYLE(0x4000), /* SS_ENDELLIPSIS */
            -1,
        );
        let l1 = child(w!("STATIC"), w!("From"), WINDOW_STYLE::default(), -1);
        let l2 = child(w!("STATIC"), w!("To"), WINDOW_STYLE::default(), -1);
        let dtp = WS_TABSTOP | WINDOW_STYLE(DTS_SHORTDATEFORMAT | DTS_SHOWNONE);
        let from = child(DATETIMEPICK_CLASSW, PCWSTR::null(), dtp, ID_FROM);
        let to = child(DATETIMEPICK_CLASSW, PCWSTR::null(), dtp, ID_TO);
        let tvs = TVS_HASBUTTONS | TVS_LINESATROOT | TVS_SHOWSELALWAYS | TVS_TRACKSELECT;
        let tv = child(
            WC_TREEVIEWW,
            PCWSTR::null(),
            WS_TABSTOP | WINDOW_STYLE(tvs),
            ID_TREE,
        );
        // Both dates start empty: no filter.
        for d in [from, to] {
            send(d, DTM_SETSYSTEMTIME, GDT_NONE.0 as usize, 0);
        }
        send(
            tv,
            TVM_SETEXTENDEDSTYLE,
            TVS_EX_DOUBLEBUFFER as usize,
            TVS_EX_DOUBLEBUFFER as isize,
        );
        let mut sfi = SHFILEINFOW::default();
        let images = SHGetFileInfoW(
            w!("C:\\"),
            FILE_ATTRIBUTE_DIRECTORY,
            Some(&mut sfi),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES,
        );
        send(tv, TVM_SETIMAGELIST, TVSIL_NORMAL as usize, images as isize);

        let dpi = GetDpiForWindow(pane).max(96);
        let mut ncm = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        let _ = SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            ncm.cbSize,
            Some(&mut ncm as *mut _ as *mut _),
            0,
            dpi,
        );
        let font = windows::Win32::Graphics::Gdi::CreateFontIndirectW(&ncm.lfMessageFont);
        for h in [title, l1, l2, from, to, tv] {
            send(h, WM_SETFONT, font.0 as usize, 1);
        }
        TREE.with(|t| {
            *t.borrow_mut() = Some(Tree {
                pane,
                tv,
                title,
                from,
                to,
                labels: [l1, l2],
                font,
                brush: CreateSolidBrush(COLORREF(0xffffff)),
                root: None,
                git: None,
                nodes: Vec::new(),
                filter: DateFilter::default(),
                matches: HashMap::new(),
                icons: HashMap::new(),
                request: None,
                fg: 0,
                bg: 0xffffff,
                dark: false,
                quiet: false,
                reload_posted: false,
            })
        });
        with(|t| t.layout());
        pane
    }
}

pub fn set_look(fg: u32, bg: u32, dark: bool) {
    with(|t| {
        t.fg = fg;
        t.bg = bg;
        t.dark = dark;
        unsafe {
            let _ = DeleteObject(t.brush.into());
            t.brush = CreateSolidBrush(colorref(bg));
        }
        send(t.tv, TVM_SETBKCOLOR, 0, colorref(bg).0 as isize);
        send(t.tv, TVM_SETTEXTCOLOR, 0, colorref(fg).0 as isize);
        theme::apply_control(t.tv, dark);
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(t.pane), None, true);
        }
    });
}

pub fn root() -> Option<PathBuf> {
    with(|t| t.root.clone()).flatten()
}

pub fn set_root(root: Option<PathBuf>) {
    with(|t| {
        t.root = root;
        t.reload();
    });
}

pub fn reveal(path: &Path) {
    with(|t| {
        t.request = Some(path.to_path_buf());
        t.reveal(path);
    });
}

/// After a save: statuses may have changed.
pub fn refresh(current: Option<&Path>) {
    with(|t| {
        t.reload();
        if let Some(p) = current {
            t.reveal(p);
        }
    });
}

pub fn take_request() -> Option<PathBuf> {
    with(|t| t.request.clone()).flatten()
}
