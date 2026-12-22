use super::*;
use windows_sys::Win32::UI::Controls::*;

type SubclassProc =
    Option<unsafe extern "system" fn(Handle, u32, usize, isize, usize, usize) -> isize>;
#[link(name = "comctl32")]
unsafe extern "system" {
    fn SetWindowSubclass(h: Handle, f: SubclassProc, id: usize, data: usize) -> i32;
    fn RemoveWindowSubclass(h: Handle, f: SubclassProc, id: usize) -> i32;
    fn DefSubclassProc(h: Handle, msg: u32, w: usize, l: isize) -> isize;
}
pub fn color(dark: bool, c: u32) -> u32 {
    if !dark {
        return c;
    }
    match c {
        0xffffff => 0x202020,
        0xf9f9f9 => 0x292929,
        0xf4efeb => 0x181818,
        0x202020 | 0x242424 => 0xf5f5f5,
        0x444444 | 0x606060 => 0xcfcfcf,
        0xe8e8e8 | 0xdedede => 0x414141,
        0xeaeaea => 0x404040,
        0xefefef => 0x373737,
        0xb35f00 => 0xffce64,
        _ => c,
    }
}
unsafe extern "system" fn child(h: Handle, dark: isize) -> i32 {
    let mut name = [0u16; 64];
    let n = GetClassNameW(h, name.as_mut_ptr(), 64);
    let name = String::from_utf16_lossy(&name[..n as usize]);
    if matches!(name.as_str(), "SysListView32" | "SysHeader32") {
        let key = windows_sys::w!("RustExplorer.Dark");
        if dark != 0 {
            if !GetPropW(h, key).is_null() {
                return 1;
            }
            SetPropW(h, key, 1usize as _);
        } else {
            RemovePropW(h, key);
        }
        SetWindowTheme(
            h,
            if dark != 0 {
                windows_sys::w!("DarkMode_Explorer")
            } else {
                windows_sys::w!("Explorer")
            },
            null(),
        );
        if name == "SysListView32" {
            if dark != 0 {
                SetWindowSubclass(GetParent(h), Some(parent_proc), 2, h as usize);
                SetWindowSubclass(h, Some(list_proc), 1, 0);
                SendMessageW(h, LVM_SETSELECTEDCOLUMN, usize::MAX, 0);
            } else {
                RemoveWindowSubclass(GetParent(h), Some(parent_proc), 2);
                RemoveWindowSubclass(h, Some(list_proc), 1);
            }
            let bg = color(dark != 0, 0xffffff) as isize;
            SendMessageW(h, LVM_SETBKCOLOR, 0, bg);
            SendMessageW(h, LVM_SETTEXTBKCOLOR, 0, CLR_NONE as isize);
            SendMessageW(h, LVM_SETTEXTCOLOR, 0, if dark != 0 { 0xfafafa } else { 0 });
        }
        InvalidateRect(h, null(), 1);
    }
    1
}
pub unsafe fn apply(h: Handle) {
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
    };
    let dark = state(|s| s.dark) as i32;
    DwmSetWindowAttribute(
        h,
        DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
        (&dark as *const i32).cast(),
        4,
    );
    // Suppress the compositor outline without removing the resizable frame.
    DwmSetWindowAttribute(
        h,
        DWMWA_BORDER_COLOR as u32,
        (&DWMWA_COLOR_NONE as *const u32).cast(),
        size_of::<u32>() as u32,
    );
    let (a, q) = edits();
    for e in [a, q] {
        SetWindowTheme(
            e,
            if dark != 0 {
                windows_sys::w!("DarkMode_Explorer")
            } else {
                windows_sys::w!("Explorer")
            },
            null(),
        );
        InvalidateRect(e, null(), 1);
    }
    child(list(), dark as isize);
    EnumChildWindows(list(), Some(child), dark as isize);
    repaint(h);
}

unsafe extern "system" fn list_proc(
    h: Handle,
    msg: u32,
    w: usize,
    l: isize,
    id: usize,
    _: usize,
) -> isize {
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(h, Some(list_proc), id);
    }

    if msg == WM_PAINT && GetUpdateRect(h, null_mut(), 0) != 0 {
        if SendMessageW(h, LVM_GETSELECTEDCOLUMN, 0, 0) >= 0 {
            DefSubclassProc(h, LVM_SETSELECTEDCOLUMN, usize::MAX, 0);
        }
    }
    if msg == WM_ERASEBKGND {
        let dc = w as HDC;
        let mut r = RECT::default();
        GetClipBox(dc, &mut r);
        SetDCBrushColor(dc, 0x202020);
        FillRect(dc, &r, GetStockObject(DC_BRUSH));
        return 1;
    }
    if msg == LVM_SETBKCOLOR {
        return DefSubclassProc(h, msg, w, 0x202020);
    }
    if msg == LVM_SETTEXTCOLOR {
        return DefSubclassProc(h, msg, w, 0xfafafa);
    }
    if msg == LVM_SETTEXTBKCOLOR {
        return DefSubclassProc(h, msg, w, CLR_NONE as isize);
    }
    if msg == LVM_SETSELECTEDCOLUMN {
        return DefSubclassProc(h, msg, usize::MAX, l);
    }
    if msg == WM_NOTIFY
        && l != 0
        && (*(l as *const NMHDR)).code == NM_CUSTOMDRAW
        && (*(l as *const NMHDR)).hwndFrom == SendMessageW(h, LVM_GETHEADER, 0, 0) as Handle
    {
        let draw = &*(l as *const NMCUSTOMDRAW);
        if draw.dwDrawStage == CDDS_PREPAINT {
            return (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT) as isize;
        }
        if draw.dwDrawStage == CDDS_POSTPAINT {
            let header = draw.hdr.hwndFrom;
            let mut tail = client(header);
            for i in 0..SendMessageW(header, HDM_GETITEMCOUNT, 0, 0) {
                let mut r = RECT::default();
                if SendMessageW(
                    header,
                    HDM_GETITEMRECT,
                    i as usize,
                    (&mut r as *mut RECT) as isize,
                ) != 0
                {
                    tail.left = tail.left.max(r.right);
                }
            }
            if tail.left < tail.right {
                SetDCBrushColor(draw.hdc, 0x282828);
                FillRect(draw.hdc, &tail, GetStockObject(DC_BRUSH));
            }
            return 0;
        }
        if draw.dwDrawStage == CDDS_ITEMPREPAINT {
            let mut text = [0u16; 256];
            let mut item = HDITEMW {
                mask: HDI_TEXT | HDI_FORMAT,
                pszText: text.as_mut_ptr(),
                cchTextMax: 256,
                ..Default::default()
            };
            SendMessageW(
                draw.hdr.hwndFrom,
                HDM_GETITEMW,
                draw.dwItemSpec,
                (&mut item as *mut HDITEMW) as isize,
            );
            let mut r = draw.rc;
            SetDCBrushColor(draw.hdc, 0x424242);
            FillRect(draw.hdc, &r, GetStockObject(DC_BRUSH));
            r.right -= 1;
            SetDCBrushColor(
                draw.hdc,
                if draw.uItemState & CDIS_HOT != 0 {
                    0x383838
                } else {
                    0x282828
                },
            );
            FillRect(draw.hdc, &r, GetStockObject(DC_BRUSH));
            SetBkMode(draw.hdc, TRANSPARENT as i32);
            SetTextColor(draw.hdc, 0xeeeeee);
            r.left += 8;
            r.right -= 5;
            DrawTextW(
                draw.hdc,
                text.as_ptr(),
                -1,
                &mut r,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            return CDRF_SKIPDEFAULT as isize;
        }
    }
    DefSubclassProc(h, msg, w, l)
}

unsafe extern "system" fn parent_proc(
    h: Handle,
    msg: u32,
    w: usize,
    l: isize,
    id: usize,
    list: usize,
) -> isize {
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(h, Some(parent_proc), id);
    }
    if msg == WM_NOTIFY && l != 0 {
        let hdr = &*(l as *const NMHDR);
        if hdr.hwndFrom as usize == list && hdr.code == NM_CUSTOMDRAW {
            let draw = &mut *(l as *mut NMLVCUSTOMDRAW);
            match draw.nmcd.dwDrawStage {
                // Never clear the shared list buffer during partial selection updates.
                CDDS_PREPAINT => return CDRF_NOTIFYITEMDRAW as isize,
                CDDS_ITEMPREPAINT => {
                    return (CDRF_NOTIFYPOSTPAINT | CDRF_NOTIFYSUBITEMDRAW) as isize;
                }
                CDDS_ITEMPOSTPAINT => {
                    let item = &draw.nmcd;
                    if draw.dwItemType == LVCDI_ITEM
                        && SendMessageW(
                            list as _,
                            LVM_GETITEMSTATE,
                            item.dwItemSpec,
                            LVIS_SELECTED as isize,
                        ) != 0
                    {
                        let mut r = item.rc;
                        if SendMessageW(list as _, LVM_GETVIEW, 0, 0) == LV_VIEW_DETAILS as isize {
                            r.left = 0;
                        }
                        r.right = r.left + 3;
                        SetDCBrushColor(item.hdc, 0xffce64);
                        FillRect(item.hdc, &r, GetStockObject(DC_BRUSH));
                    }
                    return 0;
                }
                stage if stage == CDDS_ITEMPREPAINT | CDDS_SUBITEM => {
                    let selected = SendMessageW(
                        list as _,
                        LVM_GETITEMSTATE,
                        draw.nmcd.dwItemSpec,
                        LVIS_SELECTED as isize,
                    ) != 0;
                    draw.clrTextBk = if selected { 0x804b25 } else { 0x202020 };
                    draw.clrText = 0xfafafa;
                    return CDRF_NEWFONT as isize;
                }
                _ => return 0,
            }
        }
    }
    DefSubclassProc(h, msg, w, l)
}

fn preference() -> Option<std::path::PathBuf> {
    Some(
        std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("RustExplorer")
            .join("theme.txt"),
    )
}
pub fn initial() -> bool {
    preference()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .as_deref()
        != Some("light")
}
pub fn save(dark: bool) {
    if let Some(p) = preference() {
        if let Some(dir) = p.parent() {
            if std::fs::create_dir_all(dir).is_ok() {
                let _ = std::fs::write(p, if dark { "dark" } else { "light" });
            }
        }
    }
}
