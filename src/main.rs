#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
mod features;
mod theme;
mod thumbnails;
use std::{
    cell::RefCell,
    mem::size_of,
    ptr::{null, null_mut},
};
mod actions;
mod document;
mod drag;
mod engine;
mod navigation;
mod view;
mod viewer;
use navigation::*;
use std::path::{Path, PathBuf};
use windows::core::Result;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
const WM_MOUSELEAVE: u32 = 0x02a3;
const EM_SETSEL: u32 = 0xb1;
const APPCOMMAND_BROWSER_BACKWARD: u16 = 1;
const APPCOMMAND_BROWSER_FORWARD: u16 = 2;
type Handle = HWND;
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Action {
    None,
    Tab(usize),
    Close(usize),
    Add,
    Min,
    Max,
    Quit,
    Back,
    Forward,
    Up,
    Refresh,
    Place(usize),
    New,
    Cut,
    Copy,
    Paste,
    Rename,
    Delete,
    Sort,
    AutoSort,
    View,
    More,
    Details,
    Icons,
    Address,
    Search,
    Theme,
    Pane,
    Reveal,
    OpenHit,
    External,
    Page(i32),
    Zoom(i32),
    Pan(i32, i32),
    Properties,
    Restore,
}
use Action::*;

struct State {
    viewer: Option<viewer::Viewer>,
    dark: bool,
    pane: bool,
    preview: features::Preview,
    list: Handle,
    job: Option<std::sync::mpsc::Receiver<std::io::Result<()>>>,
    cut: u32,
    smoke: bool,
    tabs: Vec<TabData>,
    active: usize,
    places: Vec<(&'static str, &'static str, String)>,
    address: Handle,
    search: Handle,
    font: HFONT,
    status: String,
    hover: Action,
    hits: Vec<(RECT, Action)>,
    dpi: i32,
}
thread_local! {static STATE:RefCell<State>=RefCell::new(State{viewer:Option::None,dark:false,pane:false,preview:Default::default(),list:null_mut(),job:Option::None,cut:0,smoke:false,tabs:vec![],active:0,places:vec![],address:null_mut(),search:null_mut(),font:null_mut(),status:String::new(),hover:Action::None,hits:vec![],dpi:96});}
fn state<T>(op: impl FnOnce(&mut State) -> T) -> T {
    STATE.with_borrow_mut(op)
}

fn edits() -> (Handle, Handle) {
    state(|s| (s.address, s.search))
}
unsafe fn client(h: Handle) -> RECT {
    let mut r = RECT::default();
    GetClientRect(h, &mut r);
    r
}
unsafe fn repaint(h: Handle) {
    InvalidateRect(h, null(), 0);
}
unsafe fn error(h: Handle, msg: &str) {
    MessageBoxW(
        h,
        wide(msg).as_ptr(),
        wide("Rust Explorer").as_ptr(),
        MB_ICONWARNING,
    );
}

unsafe fn layout(h: Handle) {
    let r = client(h);
    let d = state(|s| s.dpi);
    let p = |v: i32| v * d / 96;
    let (a, q) = edits();
    let split = r.right - p(268);
    MoveWindow(a, p(210), p(54), split - p(228), p(23), 1);
    MoveWindow(q, split + p(14), p(54), p(216), p(23), 1);

    let pw = if state(|s| s.pane) {
        p(features::width(r.right * 96 / d))
    } else if IsZoomed(h) == 0 {
        p(5)
    } else {
        0
    };
    MoveWindow(
        state(|s| s.list),
        p(202),
        p(139),
        r.right - p(202) - pw,
        r.bottom - p(165),
        1,
    );
    repaint(h);
}
unsafe fn update_fields(h: Handle, path: &str, name: &str) {
    let (a, q) = edits();
    SetWindowTextW(h, wide(&format!("{name} - Rust Explorer")).as_ptr());
    SetWindowTextW(
        a,
        wide(if path.starts_with("::") { name } else { path }).as_ptr(),
    );
    SetWindowTextW(q, wide("").as_ptr());
    SendMessageW(
        q,
        0x1501,
        0,
        wide(&format!("Search {name}")).as_ptr() as isize,
    );
}

unsafe fn popup(h: Handle, items: &[&str]) -> usize {
    let menu = CreatePopupMenu();
    for (i, item) in items.iter().enumerate() {
        AppendMenuW(menu, MF_STRING, i + 1, wide(item).as_ptr());
    }
    let mut pt = POINT::default();
    GetCursorPos(&mut pt);
    let id = TrackPopupMenu(menu, TPM_RETURNCMD, pt.x, pt.y, 0, h, null()) as usize;
    DestroyMenu(menu);
    id
}

unsafe fn read_edit(h: Handle) -> String {
    let mut buf = vec![0; 32768];
    let n = GetWindowTextW(h, buf.as_mut_ptr(), 32768);
    String::from_utf16_lossy(&buf[..n as usize])
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
unsafe fn font(size: i32, icons: bool) -> HFONT {
    CreateFontW(
        -size,
        0,
        0,
        0,
        400,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        if icons {
            windows_sys::w!("Segoe Fluent Icons")
        } else {
            windows_sys::w!("Segoe UI")
        },
    )
}
struct Surface {
    dark: bool,
    dc: HDC,
    hover: Action,
    hits: Vec<(RECT, Action)>,
}
impl Surface {
    unsafe fn fill(&self, r: RECT, color: u32, radius: i32) {
        if RectVisible(self.dc, &r) == 0 {
            return;
        }
        let brush = CreateSolidBrush(theme::color(self.dark, color));
        if radius == 0 {
            FillRect(self.dc, &r, brush);
        } else {
            let prev = SelectObject(self.dc, brush);
            let pen = SelectObject(self.dc, GetStockObject(NULL_PEN));
            RoundRect(self.dc, r.left, r.top, r.right, r.bottom, radius, radius);
            SelectObject(self.dc, prev);
            SelectObject(self.dc, pen);
        }
        DeleteObject(brush);
    }
    unsafe fn label(
        &self,
        mut r: RECT,
        text: &str,
        size: i32,
        icon: bool,
        color: u32,
        center: bool,
    ) {
        if RectVisible(self.dc, &r) == 0 {
            return;
        }
        let f = font(size, icon);
        let old = SelectObject(self.dc, f);
        SetTextColor(self.dc, theme::color(self.dark, color));
        DrawTextW(
            self.dc,
            wide(text).as_ptr(),
            -1,
            &mut r,
            DT_SINGLELINE
                | DT_VCENTER
                | DT_END_ELLIPSIS
                | DT_NOPREFIX
                | if center { DT_CENTER } else { 0 },
        );
        SelectObject(self.dc, old);
        DeleteObject(f);
    }
    unsafe fn button(&mut self, r: RECT, a: Action, glyph: &str, label: &str) {
        self.hits.push((r, a));
        let hot = self.hover == a;
        if hot {
            self.fill(r, if a == Quit { 0x2311c4 } else { 0xeaeaea }, 8)
        }
        let color = if hot && a == Quit { 0xffffff } else { 0x242424 };
        let tiny = matches!(a, Close(_) | Quit | Min | Max);
        let mut ir = r;
        if !label.is_empty() {
            ir.right = r.left + 34;
        }
        self.label(ir, glyph, if tiny { 11 } else { 16 }, true, color, true);
        if !label.is_empty() {
            self.label(
                RECT {
                    left: r.left + 35,
                    ..r
                },
                label,
                14,
                false,
                color,
                false,
            )
        }
    }
}
unsafe fn paint(h: Handle) {
    let mut ps = PAINTSTRUCT::default();
    let out = BeginPaint(h, &mut ps);
    let r = client(h);
    let dc = CreateCompatibleDC(out);
    let dirty = ps.rcPaint;
    let (bw, bh) = (dirty.right - dirty.left, dirty.bottom - dirty.top);
    let bmp = CreateCompatibleBitmap(out, bw.max(1), bh.max(1));
    let old = SelectObject(dc, bmp);
    let d = state(|s| s.dpi);
    SetMapMode(dc, MM_ANISOTROPIC);
    SetWindowExtEx(dc, 96, 96, null_mut());
    SetViewportExtEx(dc, d, d, null_mut());
    SetViewportOrgEx(dc, -dirty.left, -dirty.top, null_mut());
    SetBkMode(dc, TRANSPARENT as i32);
    let w = (r.right * 96 + d - 1) / d;
    let height = (r.bottom * 96 + d - 1) / d;
    state(|s| {
        let mut c = Surface {
            dark: s.dark,
            dc,
            hover: s.hover,
            hits: vec![],
        };
        let white = 0xffffff;
        let line = 0xe8e8e8;
        let bg = 0xf9f9f9;
        c.fill(rect(0, 0, w, height), white, 0);
        c.fill(rect(0, 0, w, 90), bg, 0);
        c.fill(rect(0, 0, w, 40), 0xf4efeb, 0);
        let tw = ((w - 200) / s.tabs.len().max(1) as i32).clamp(56, 238);
        for (i, t) in s.tabs.iter().enumerate() {
            let x = 8 + i as i32 * tw;
            let r = rect(x, 6, tw, 34);
            c.hits.push((r, Tab(i)));
            if i == s.active || s.hover == Tab(i) {
                c.fill(rect(x, 6, tw, 42), bg, 15)
            }
            c.label(
                rect(x + 10, 6, 22, 34),
                "\u{e8b7}",
                17,
                true,
                0x008ed7,
                true,
            );
            c.label(
                rect(x + 38, 6, (tw - 72).max(0), 34),
                &t.name,
                13,
                false,
                0x202020,
                false,
            );
            c.button(rect(x + tw - 31, 11, 25, 25), Close(i), "\u{e711}", "");
        }
        c.button(
            rect(14 + tw * s.tabs.len() as i32, 8, 30, 30),
            Add,
            "\u{e710}",
            "",
        );
        for (i, (a, g)) in [
            (Min, "\u{e921}"),
            (
                Max,
                if IsZoomed(h) != 0 {
                    "\u{e923}"
                } else {
                    "\u{e922}"
                },
            ),
            (Quit, "\u{e8bb}"),
        ]
        .iter()
        .enumerate()
        {
            c.button(rect(w - 138 + 46 * i as i32, 0, 46, 36), *a, g, "");
        }
        if let Some(v) = &mut s.viewer {
            viewer::draw(&mut c, v, w, height);
            s.hits = c.hits;
            return;
        }
        for (i, (a, g)) in [
            (Back, "\u{e72b}"),
            (Forward, "\u{e72a}"),
            (Up, "\u{e74a}"),
            (Refresh, "\u{e72c}"),
        ]
        .iter()
        .enumerate()
        {
            c.button(rect(8 + i as i32 * 40, 48, 34, 34), *a, g, "");
        }
        for r in [rect(174, 47, w - 450, 36), rect(w - 268, 47, 255, 36)] {
            c.fill(
                RECT {
                    bottom: r.bottom + 1,
                    ..r
                },
                0xdedede,
                10,
            );
            c.fill(r, white, 10)
        }
        c.label(rect(178, 47, 30, 36), "\u{e8b7}", 16, true, 0x008ed7, true);

        c.button(rect(12, 97, 82, 34), New, "\u{e948}", "New");
        for (i, (a, g)) in [
            (Cut, "\u{e8c6}"),
            (Copy, "\u{e8c8}"),
            (Paste, "\u{e77f}"),
            (Rename, "\u{e8ac}"),
            (Delete, "\u{e74d}"),
        ]
        .iter()
        .enumerate()
        {
            c.button(rect(110 + i as i32 * 46, 97, 36, 34), *a, g, "");
        }
        for x in [99, 341, 540] {
            c.fill(rect(x, 103, 1, 22), line, 0)
        }
        c.button(rect(351, 97, 87, 34), Sort, "\u{e8cb}", "Sort  ˅");
        c.button(rect(444, 97, 90, 34), View, "\u{e8fd}", "View  ˅");
        let auto = s.tabs.get(s.active).is_some_and(|t| t.auto_sort);
        let compact = w < 795;
        let button = rect(547, 97, if compact { 38 } else { 108 }, 34);
        if auto {
            c.fill(button, if s.dark { 0x543b25 } else { 0xffefdb }, 8);
        }
        c.button(
            button,
            AutoSort,
            if auto { "\u{e73e}" } else { "\u{e8ef}" },
            if compact { "" } else { "Auto sort" },
        );
        if auto {
            c.fill(
                rect(button.left + 9, 128, button.right - button.left - 18, 3),
                0xb35f00,
                3,
            );
        }
        c.button(rect(button.right + 4, 97, 36, 34), More, "\u{e712}", "");
        c.fill(rect(0, 138, w, 1), line, 0);
        c.fill(rect(201, 146, 1, height - 182), line, 0);
        let mut y = 148;
        for (i, (label, g, path)) in s.places.iter().enumerate() {
            if i == 2 || i == 8 {
                c.fill(rect(16, y + 7, 169, 1), line, 0);
                y += 16
            }
            if y + 33 > height - 26 {
                break;
            }
            let r = rect(5, y, 190, 33);
            if s.tabs
                .get(s.active)
                .is_some_and(|t| t.path.eq_ignore_ascii_case(path) || t.name == *label)
            {
                c.fill(r, 0xefefef, 8);
                c.fill(rect(5, y + 9, 3, 15), 0xb35f00, 3)
            }
            c.button(r, Place(i), "", label);
            c.label(
                rect(6, y, 34, 33),
                g,
                16,
                true,
                [
                    0x4158be, 0xad6d21, 0xc78500, 0x648400, 0xc67712, 0xb45084, 0x394adc, 0xaa47a0,
                    0x419ee1, 0x9a752a,
                ][i],
                true,
            );
            y += 34;
        }
        c.label(
            rect(15, height - 26, w - 96, 26),
            &s.status,
            12,
            false,
            0x444444,
            false,
        );
        c.button(rect(w - 62, height - 26, 27, 26), Details, "\u{e8fd}", "");
        c.button(rect(w - 33, height - 26, 27, 26), Icons, "\u{e91b}", "");
        if s.pane && dirty.right > (w - features::width(w)) * d / 96 && dirty.bottom > 139 * d / 96
        {
            features::draw(&c, &s.preview, w, height)
        }
        let pw = if w > 870 { 106 } else { 34 };
        if s.pane {
            c.fill(rect(w - pw - 12, 97, pw, 34), 0xefefef, 8)
        }
        c.button(
            rect(w - pw - 12, 97, pw, 34),
            Pane,
            "\u{e8a1}",
            if pw > 34 { "Preview" } else { "" },
        );
        c.button(
            rect(w - pw - 56, 97, 36, 34),
            Theme,
            if s.dark { "\u{e706}" } else { "\u{e708}" },
            "",
        );
        c.button(
            rect(w - 51, 48, 34, 34),
            if s.tabs.get(s.active).is_some_and(|t| !t.query.is_empty()) {
                Back
            } else {
                Search
            },
            if s.tabs.get(s.active).is_some_and(|t| !t.query.is_empty()) {
                "\u{e711}"
            } else {
                "\u{e721}"
            },
            "",
        );
        s.hits = c.hits;
    });
    SetMapMode(dc, MM_TEXT);
    SetViewportOrgEx(dc, 0, 0, null_mut());
    BitBlt(out, dirty.left, dirty.top, bw, bh, dc, 0, 0, SRCCOPY);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    EndPaint(h, &ps);
}
unsafe fn hover(h: Handle, next: Action) {
    state(|s| {
        let old = std::mem::replace(&mut s.hover, next);
        if old == next {
            return;
        }
        for (r, a) in &s.hits {
            if *a == old || *a == next {
                let px = |n: i32| n * s.dpi / 96;
                let region = RECT {
                    left: px(r.left) - 2,
                    top: px(r.top) - 2,
                    right: px(r.right) + 2,
                    bottom: px(r.bottom + 8) + 2,
                };
                InvalidateRect(h, &region, 0);
            }
        }
    })
}
fn hit(x: i32, y: i32) -> Action {
    state(|s| {
        let (x, y) = (x * 96 / s.dpi, y * 96 / s.dpi);
        s.hits
            .iter()
            .rev()
            .find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
            .map_or(Action::None, |p| p.1)
    })
}
unsafe fn dispatch(h: Handle, a: Action) {
    if state(|s| s.tabs.is_empty()) {
        return;
    }
    if viewer::control(h, a) {
        return;
    }
    if let Err(e) = actions::run(h, a) {
        error(h, &e.to_string())
    }
}
unsafe extern "system" fn proc(h: Handle, msg: u32, w: usize, l: isize) -> isize {
    let x = l as i16 as i32;
    let y = (l >> 16) as i16 as i32;
    match msg {
        WM_NCCALCSIZE => {
            // Paint the full restored window. Only a maximized window overhangs the work area.
            if IsZoomed(h) != 0 {
                let r = &mut *(l as *mut RECT);
                let pad = GetSystemMetrics(SM_CXPADDEDBORDER);
                let dx = GetSystemMetrics(SM_CXSIZEFRAME) + pad;
                let dy = GetSystemMetrics(SM_CYSIZEFRAME) + pad;
                r.left += dx;
                r.right -= dx;
                r.top += dy;
                r.bottom -= dy;
            }
            return 0;
        }
        WM_NCHITTEST => {
            let mut p = POINT { x, y };
            ScreenToClient(h, &mut p);
            let dpi = state(|s| s.dpi);
            if IsZoomed(h) == 0 {
                let r = client(h);
                let edge = 5 * dpi / 96;
                let side = match (
                    p.x < edge,
                    p.x >= r.right - edge,
                    p.y < edge,
                    p.y >= r.bottom - edge,
                ) {
                    (true, _, true, _) => HTTOPLEFT,
                    (_, true, true, _) => HTTOPRIGHT,
                    (true, _, _, true) => HTBOTTOMLEFT,
                    (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, _, _, _) => HTLEFT,
                    (_, true, _, _) => HTRIGHT,
                    (_, _, true, _) => HTTOP,
                    (_, _, _, true) => HTBOTTOM,
                    _ => HTCLIENT,
                };
                if side != HTCLIENT {
                    return side as isize;
                }
            }
            if p.y * 96 < 40 * dpi && hit(p.x, p.y) == Action::None {
                return HTCAPTION as isize;
            }
            return HTCLIENT as isize;
        }
        WM_GETMINMAXINFO => {
            let d = state(|s| s.dpi);
            (*(l as *mut MINMAXINFO)).ptMinTrackSize = POINT {
                x: 720 * d / 96,
                y: 590 * d / 96,
            };
            return 0;
        }
        WM_SIZE if w != SIZE_MINIMIZED as usize && !edits().0.is_null() => {
            layout(h);
            return 0;
        }
        WM_APPCOMMAND => {
            // Some mouse drivers send a browser command instead of a button event.
            match ((l >> 16) as u16) & 0x0fff {
                APPCOMMAND_BROWSER_BACKWARD => dispatch(h, Back),
                APPCOMMAND_BROWSER_FORWARD => dispatch(h, Forward),
                _ => return DefWindowProcW(h, msg, w, l),
            }
            return 1;
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL if viewer::active() => {
            let sign = ((w >> 16) as i16).signum() as i32;
            dispatch(
                h,
                if w & 8 != 0 {
                    Zoom(sign * 25)
                } else if msg == WM_MOUSEHWHEEL {
                    Pan(sign * 100, 0)
                } else if w & 4 != 0 {
                    Pan(-sign * 100, 0)
                } else {
                    Pan(0, -sign * 78)
                },
            );
            return 0;
        }
        WM_MOUSEMOVE => {
            hover(h, hit(x, y));
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: h,
                ..Default::default()
            };
            TrackMouseEvent(&mut track);
            return 0;
        }
        WM_MOUSELEAVE => {
            hover(h, Action::None);
            return 0;
        }
        WM_LBUTTONUP => {
            let a = hit(x, y);
            if a != Action::None {
                dispatch(h, a)
            }
            return 0;
        }
        WM_MBUTTONUP => {
            if let Tab(i) = hit(x, y) {
                dispatch(h, Close(i))
            }
            return 0;
        }
        WM_NOTIFY if l != 0 => return view::notify(h, l),
        WM_CONTEXTMENU if w as Handle == list() => {
            actions::context(h);
            return 0;
        }
        msg if msg == WM_APP + 2 => {
            dispatch(h, OpenHit);
            return 0;
        }
        msg if msg == WM_APP + 3 => {
            dispatch(h, Refresh);
            return 0;
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX if state(|s| s.dark) => {
            SetTextColor(w as _, 0xfafafa);
            SetBkColor(w as _, 0x202020);
            SetDCBrushColor(w as _, 0x202020);
            return GetStockObject(DC_BRUSH) as isize;
        }
        msg if msg == WM_APP + 4 || msg == WM_TIMER => {
            if viewer::active() {
                viewer::tick(h);
                return 0;
            }
            thumbnails::poll();
            sync(h);
            return 0;
        }
        WM_PAINT => {
            paint(h);
            return 0;
        }
        WM_ERASEBKGND => return 1,
        WM_CLOSE => {
            if state(|s| s.job.is_some()) {
                error(h, "Wait for the current file operation to finish.");
                return 0;
            }
            DestroyWindow(h);
            return 0;
        }
        WM_DESTROY => {
            drag::unregister(h);
            KillTimer(h, 1);

            PostQuitMessage(0);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, msg, w, l)
}
unsafe fn keyboard(h: Handle, m: &MSG) -> bool {
    let key = m.wParam as u16;
    let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
    let alt = GetKeyState(VK_MENU as i32) < 0;
    if viewer::active() {
        if alt && key == VK_LEFT {
            dispatch(h, Back);
            return true;
        }
        return viewer::key(h, key, ctrl);
    }
    let (a, q) = edits();
    let edit = m.hwnd == a || m.hwnd == q;
    if view::editing() {
        return false;
    }
    if key == VK_ESCAPE && searching() {
        dispatch(h, Back);
        return true;
    }
    if ctrl && GetKeyState(VK_SHIFT as i32) < 0 && matches!(key, 0x31 | 0x32 | 0x36) {
        if key == 0x36 {
            dispatch(h, Details)
        } else {
            view::large(key == 0x31)
        }
        return true;
    }
    if !edit && ctrl && key == 0x41 {
        view::mark(usize::MAX, true);
        return true;
    }
    let action = match key {
        0x50 if alt => Pane,
        0x44 if ctrl && GetKeyState(VK_SHIFT as i32) < 0 => Theme,
        0x54 if ctrl => Add,
        0x57 if ctrl => Close(state(|s| s.active)),
        VK_TAB if ctrl => Tab(state(|s| (s.active + 1) % s.tabs.len())),
        VK_LEFT if alt => Back,
        VK_RIGHT if alt => Forward,
        VK_UP if alt => Up,
        VK_F5 => Refresh,
        VK_F2 if !edit => Rename,
        VK_DELETE if !edit => Delete,
        VK_BACK if !edit => Back,
        VK_RETURN if !edit => {
            if ctrl {
                Reveal
            } else {
                OpenHit
            }
        }
        0x43 if ctrl && !edit => Copy,
        0x56 if ctrl && !edit => Paste,
        0x58 if ctrl && !edit => Cut,
        0x4e if ctrl && GetKeyState(VK_SHIFT as i32) < 0 => New,
        VK_RETURN if edit => {
            if m.hwnd == a {
                Address
            } else {
                Search
            }
        }
        VK_ESCAPE if edit => {
            let i = state(|s| s.active);
            select(h, i);
            SetFocus(h);
            return true;
        }
        0x4c if ctrl => Address,
        0x44 if alt => Address,
        0x46 | 0x45 if ctrl => Search,
        0x41 if edit && ctrl => {
            SendMessageW(m.hwnd, EM_SETSEL, 0, -1);
            return true;
        }
        _ => return false,
    };
    if matches!(action, Address | Search) && key != VK_RETURN {
        let target = if action == Address { a } else { q };
        SetFocus(target);
        SendMessageW(target, EM_SETSEL, 0, -1);
    } else {
        dispatch(h, action)
    }
    true
}
unsafe fn start(smoke: bool) -> Result<()> {
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE);
    state(|s| s.smoke = smoke);
    use windows_sys::Win32::UI::Controls::{
        ICC_LISTVIEW_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx,
    };
    InitCommonControlsEx(&INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_LISTVIEW_CLASSES,
    });
    let instance = GetModuleHandleW(null());
    let class = windows_sys::w!("RustExplorerWindow");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: instance,
        lpszClassName: class,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hIcon: LoadIconW(instance, 101usize as *const u16),
        ..Default::default()
    };
    let d = GetDpiForSystem() as i32;
    let dark = smoke || std::env::args().any(|a| a == "--dark") || theme::initial();
    state(|s| {
        s.dpi = d;
        s.dark = dark
    });
    if RegisterClassW(&wc) == 0 {
        return Err(windows::core::Error::from_thread());
    }
    let h = CreateWindowExW(
        0,
        class,
        windows_sys::w!("Rust Explorer"),
        WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU | WS_CLIPCHILDREN,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        1120 * d / 96,
        740 * d / 96,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    if h.is_null() {
        return Err(windows::core::Error::from_thread());
    }
    for (role, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
        let size = GetSystemMetrics(metric);
        let icon = LoadImageW(
            instance,
            101usize as *const u16,
            IMAGE_ICON,
            size,
            size,
            LR_SHARED,
        );
        if !icon.is_null() {
            SendMessageW(h, WM_SETICON, role as usize, icon as isize);
        }
    }
    SetWindowPos(
        h,
        null_mut(),
        0,
        0,
        0,
        0,
        SWP_FRAMECHANGED | SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
    );
    let create_edit = || {
        CreateWindowExW(
            0,
            windows_sys::w!("EDIT"),
            null(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            0,
            0,
            1,
            1,
            h,
            null_mut(),
            instance,
            null(),
        )
    };
    let (a, q) = (create_edit(), create_edit());
    let f = font(14 * d / 96, false);
    let list = view::create(h, d);
    if list.is_null() {
        return Err(windows::core::Error::from_thread());
    }
    SendMessageW(list, WM_SETFONT, f as usize, 1);
    state(|s| s.list = list);
    for e in [a, q] {
        SendMessageW(e, WM_SETFONT, f as usize, 1);
    }
    let places = navigation::places();
    state(|s| {
        s.address = a;
        s.search = q;
        s.font = f;
        s.places = places
    });
    let path = std::env::args()
        .skip(1)
        .find(|a| !a.starts_with("--"))
        .unwrap_or_else(|| HOME.into());
    drag::register(h)?;
    theme::apply(h);
    layout(h);
    let root = std::env::current_dir().unwrap();
    let file = root.join(&path);
    let initial = if smoke {
        root.to_str().unwrap()
    } else if file.is_file() {
        file.parent()
            .and_then(Path::to_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(HOME)
    } else {
        &path
    };
    add(h, initial);
    if std::env::args().any(|a| a == "--preview") || smoke {
        dispatch(h, Pane)
    }
    if std::env::args().any(|s| s == "--extra-large") {
        view::large(true)
    } else if std::env::args().any(|s| s == "--large") {
        view::large(false)
    }
    if !smoke {
        if file.is_file() {
            actions::open_file(h, file);
        }
        ShowWindow(h, SW_SHOW);
    }
    SetTimer(h, 1, 100, Option::None);
    let started = std::time::Instant::now();
    let mut phase = 0;
    let mut m = MSG::default();
    while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
        // Handle side buttons before child controls can consume them or generate
        // a second navigation through DefWindowProc's WM_APPCOMMAND handling.
        if matches!(
            m.message,
            WM_XBUTTONDOWN
                | WM_XBUTTONDBLCLK
                | WM_XBUTTONUP
                | WM_NCXBUTTONDOWN
                | WM_NCXBUTTONDBLCLK
                | WM_NCXBUTTONUP
        ) && (m.hwnd == h || IsChild(h, m.hwnd) != 0)
        {
            let action = match (m.wParam >> 16) as u16 {
                XBUTTON1 => Back,
                XBUTTON2 => Forward,
                _ => Action::None,
            };
            if action != Action::None {
                if matches!(m.message, WM_XBUTTONUP | WM_NCXBUTTONUP) {
                    dispatch(h, action);
                }
                continue;
            }
        }
        if smoke && m.message == WM_TIMER && m.hwnd == h {
            if started.elapsed().as_secs() > 15 {
                std::process::exit(10 + phase)
            }
            if phase == 7 || tab(|t| t.worker.is_none()) {
                match phase {
                    0 => {
                        assert!(tab(|t| t.rows.iter().any(|r| r.name == "src")));
                        let before =
                            tab(|t| t.rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>());
                        dispatch(h, AutoSort);
                        assert!(tab(|t| t.auto_sort
                            && t.rows.windows(2).all(|pair| pair[0].dir
                                || (!pair[1].dir && pair[0].kind <= pair[1].kind))));
                        dispatch(h, AutoSort);
                        assert_eq!(
                            before,
                            tab(|t| t.rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>())
                        );
                        navigate(h, root.join("src").display().to_string());
                        phase = 1
                    }
                    1 => {
                        SetWindowTextW(q, wide("main.rs").as_ptr());
                        dispatch(h, Search);
                        phase = 2
                    }
                    2 => {
                        assert_eq!(tab(|t| t.rows.len()), 1);
                        view::mark(0, true);
                        phase = 3
                    }
                    3 if state(|s| {
                        s.preview
                            .content
                            .as_ref()
                            .is_some_and(|c| c.text.contains("windows_subsystem"))
                    }) =>
                    {
                        dispatch(h, Back);
                        dispatch(h, Back);
                        dispatch(h, Add);
                        dispatch(h, Close(1));
                        dispatch(h, Theme);
                        phase = 4
                    }
                    4 => {
                        assert_eq!(tab(|t| t.path.clone()), root.display().to_string());
                        for msg in [WM_XBUTTONDOWN, WM_XBUTTONUP] {
                            PostMessageW(list, msg, (XBUTTON2 as usize) << 16, 0);
                        }
                        phase = 5;
                    }
                    5 => {
                        assert_eq!(
                            tab(|t| t.path.clone()),
                            root.join("src").display().to_string()
                        );
                        for msg in [WM_XBUTTONDOWN, WM_XBUTTONUP] {
                            PostMessageW(a, msg, (XBUTTON1 as usize) << 16, 0);
                        }
                        phase = 6;
                    }
                    6 => {
                        assert_eq!(tab(|t| t.path.clone()), root.display().to_string());
                        SendMessageW(
                            h,
                            WM_APPCOMMAND,
                            h as usize,
                            (APPCOMMAND_BROWSER_FORWARD as isize) << 16,
                        );
                        assert_eq!(
                            tab(|t| t.path.clone()),
                            root.join("src").display().to_string()
                        );
                        use windows_sys::Win32::UI::Controls::*;
                        for extra in [false, true, false] {
                            view::large(extra);
                            assert_eq!(
                                SendMessageW(list, LVM_GETVIEW, 0, 0),
                                LV_VIEW_ICON as isize
                            );
                        }
                        dispatch(h, Details);
                        assert_eq!(
                            SendMessageW(list, LVM_GETVIEW, 0, 0),
                            LV_VIEW_DETAILS as isize
                        );
                        viewer::open(h, root.join("assets/folder.png"));
                        assert!(viewer::active());
                        phase = 7;
                    }
                    7 if viewer::ready() => {
                        viewer::key(h, VK_ESCAPE, false);
                        assert!(!viewer::active());
                        DestroyWindow(h);
                        continue;
                    }
                    _ => {}
                }
            }
        }
        if matches!(m.message, WM_KEYDOWN | WM_SYSKEYDOWN) && keyboard(h, &m) {
            continue;
        }
        TranslateMessage(&m);
        DispatchMessageW(&m);
    }
    DeleteObject(f);
    windows::Win32::System::Ole::OleUninitialize();
    Ok(())
}
fn main() {
    unsafe {
        let smoke = std::env::args().nth(1).as_deref() == Some("--smoke-test");
        if let Err(e) = start(smoke) {
            if !smoke {
                error(null_mut(), &e.to_string())
            }
            std::process::exit(e.code().0)
        }
    }
}
