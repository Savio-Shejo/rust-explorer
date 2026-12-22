use super::*;
use windows_sys::Win32::UI::Controls::*;
pub fn bitmap(mut img: image::RgbaImage) -> usize {
    let (w, h) = img.dimensions();
    for pixel in img.pixels_mut() {
        let a = pixel[3] as u16;
        pixel.0.swap(0, 2);
        for c in &mut pixel.0[..3] {
            *c = (*c as u16 * a / 255) as u8
        }
    }
    unsafe { CreateBitmap(w as i32, h as i32, 1, 32, img.as_ptr().cast()) as usize }
}
unsafe fn icons(n: i32) -> HIMAGELIST {
    let list = ImageList_Create(n, n, ILC_COLOR32, 6, 1);
    for (i, rgb) in [
        [250, 181, 44],
        [211, 219, 228],
        [93, 170, 230],
        [79, 190, 149],
        [176, 139, 241],
        [238, 112, 102],
    ]
    .iter()
    .enumerate()
    {
        let img = image::RgbaImage::from_fn(n as u32, n as u32, |x, y| {
            let (x, y) = (x * 32 / n as u32, y * 32 / n as u32);
            let c = if i == 0 {
                if !(1..31).contains(&x) || !(5..28).contains(&y) || y < 9 && x > 13 {
                    return image::Rgba([0; 4]);
                }
                if y < 12 {
                    [238, 154, 25]
                } else if y < 15 {
                    [255, 221, 105]
                } else {
                    *rgb
                }
            } else {
                if !(5..27).contains(&x) || !(2..30).contains(&y) || x > 19 && x - 19 > y - 2 {
                    return image::Rgba([0; 4]);
                }
                if (10..13).contains(&y) || (16..19).contains(&y) || (22..24).contains(&y) {
                    if (9..23).contains(&x) {
                        [100, 121, 145]
                    } else {
                        *rgb
                    }
                } else {
                    *rgb
                }
            };
            image::Rgba([c[0], c[1], c[2], 255])
        });
        let b = bitmap(img) as HBITMAP;
        ImageList_Add(list, b, null_mut());
        DeleteObject(b);
    }
    list
}
pub unsafe fn create(h: Handle, d: i32) -> Handle {
    let list = CreateWindowExW(
        0,
        WC_LISTVIEWW,
        null(),
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | WS_CLIPSIBLINGS
            | LVS_AUTOARRANGE
            | LVS_REPORT
            | LVS_OWNERDATA
            | LVS_SHOWSELALWAYS
            | LVS_EDITLABELS,
        0,
        0,
        1,
        1,
        h,
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    if list.is_null() {
        return list;
    }
    SendMessageW(
        list,
        LVM_SETEXTENDEDLISTVIEWSTYLE,
        0,
        (LVS_EX_DOUBLEBUFFER | LVS_EX_FULLROWSELECT | LVS_EX_LABELTIP | LVS_EX_HEADERDRAGDROP)
            as isize,
    );
    for (i, (name, width)) in [
        ("Name", 290),
        ("Date modified", 171),
        ("Type", 132),
        ("Size", 95),
    ]
    .iter()
    .enumerate()
    {
        let mut label = wide(name);
        let col = LVCOLUMNW {
            mask: LVCF_WIDTH | LVCF_TEXT | LVCF_SUBITEM | LVCF_FMT,
            fmt: if i == 3 { LVCFMT_RIGHT } else { LVCFMT_LEFT },
            cx: width * d / 96,
            pszText: label.as_mut_ptr(),
            iSubItem: i as i32,
            ..Default::default()
        };
        SendMessageW(
            list,
            LVM_INSERTCOLUMNW,
            i,
            (&col as *const LVCOLUMNW) as isize,
        );
    }
    for (kind, size) in [(LVSIL_SMALL, 20), (LVSIL_NORMAL, 64)] {
        SendMessageW(
            list,
            LVM_SETIMAGELIST,
            kind as usize,
            icons(size * d / 96) as isize,
        );
    }
    list
}
pub unsafe fn selected() -> Vec<PathBuf> {
    let l = list();
    let mut i = -1isize;
    let mut paths = vec![];
    loop {
        i = SendMessageW(l, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
        if i < 0 {
            break;
        }
        if let Some(p) = tab(|t| t.rows.get(i as usize).map(|r| r.path.clone())) {
            paths.push(p)
        }
    }
    paths
}
pub unsafe fn mark(i: usize, yes: bool) {
    let item = LVITEMW {
        stateMask: LVIS_SELECTED | LVIS_FOCUSED,
        state: if yes {
            LVIS_SELECTED | if i == usize::MAX { 0 } else { LVIS_FOCUSED }
        } else {
            0
        },
        ..Default::default()
    };
    SendMessageW(
        list(),
        LVM_SETITEMSTATE,
        i,
        (&item as *const LVITEMW) as isize,
    );
}
pub unsafe fn count(reset: bool) {
    let l = list();
    let n = tab(|t| t.rows.len());
    if reset {
        mark(usize::MAX, false);
    }
    SendMessageW(
        l,
        LVM_SETITEMCOUNT,
        n,
        if reset { 0 } else { LVSICF_NOSCROLL as isize },
    );
    if reset && n > 0 {
        SendMessageW(l, LVM_ENSUREVISIBLE, 0, 0);
    }
    if reset {
        InvalidateRect(l, null(), 0);
    }
}
pub unsafe fn sort(col: i32) {
    let keep = selected()
        .into_iter()
        .collect::<std::collections::HashSet<_>>();
    tab(|t| {
        if col >= 0 {
            t.reverse = !t.auto_sort && t.col == col && !t.reverse;
            t.auto_sort = false;
            t.col = col;
        }
        let (column, reverse) = if t.auto_sort {
            (2, false)
        } else {
            (t.col, t.reverse)
        };
        engine::sort(&mut t.rows, column, reverse, !t.query.is_empty())
    });
    if col >= 0 {
        repaint(GetParent(list()));
    }
    mark(usize::MAX, false);
    if !keep.is_empty() {
        let indices = tab(|t| {
            t.rows
                .iter()
                .enumerate()
                .filter_map(|(i, r)| keep.contains(&r.path).then_some(i))
                .collect::<Vec<_>>()
        });
        for i in indices {
            mark(i, true)
        }
    }
    InvalidateRect(list(), null(), 0);
}
pub unsafe fn column() {
    let mut text = wide(if searching() {
        "Folder"
    } else {
        "Date modified"
    });
    let col = LVCOLUMNW {
        mask: LVCF_TEXT,
        pszText: text.as_mut_ptr(),
        ..Default::default()
    };
    SendMessageW(
        list(),
        LVM_SETCOLUMNW,
        1,
        (&col as *const LVCOLUMNW) as isize,
    );
}
pub unsafe fn notify(h: Handle, l: isize) -> isize {
    let hdr = &*(l as *const NMHDR);
    if hdr.hwndFrom != list() || state(|s| s.tabs.is_empty()) {
        return 0;
    }
    match hdr.code {
        LVN_GETDISPINFOW => {
            let item = &mut (*(l as *mut NMLVDISPINFOW)).item;
            tab(|t| {
                if let Some(row) = t.rows.get(item.iItem as usize) {
                    if item.mask & LVIF_TEXT != 0 && !item.pszText.is_null() && item.cchTextMax > 0
                    {
                        let v = row.cell(item.iSubItem, !t.query.is_empty());
                        let mut n = 0;
                        for c in v.encode_utf16().take(item.cchTextMax as usize - 1) {
                            *item.pszText.add(n) = c;
                            n += 1
                        }
                        *item.pszText.add(n) = 0;
                    }
                    if item.mask & LVIF_IMAGE != 0 {
                        item.iImage = if let Some(index) = thumbnails::request(row) {
                            index
                        } else if row.dir {
                            0
                        } else {
                            match row.kind.split_whitespace().next().unwrap_or("") {
                                "PNG" | "JPG" | "WEBP" | "GIF" => 3,
                                "MP4" | "MP3" | "MKV" => 4,
                                "PDF" => 5,
                                "DOCX" | "RS" | "EXE" | "TXT" => 2,
                                _ => 1,
                            }
                        };
                    }
                }
            });
        }
        LVN_BEGINDRAG => {
            if !virtual_folder() {
                drag::start();
            }
        }
        LVN_COLUMNCLICK => sort((*(l as *const NMLISTVIEW)).iSubItem),
        NM_DBLCLK => {
            if (*(l as *const NMITEMACTIVATE)).iItem >= 0 {
                PostMessageW(h, WM_APP + 2, 0, 0);
            }
        }
        LVN_BEGINLABELEDITW => return virtual_folder() as isize,
        LVN_ENDLABELEDITW => {
            let item = &(*(l as *const NMLVDISPINFOW)).item;
            if !item.pszText.is_null() {
                let name = windows::core::PCWSTR(item.pszText)
                    .to_string()
                    .unwrap_or_default();
                if let Some(p) = tab(|t| t.rows.get(item.iItem as usize).map(|r| r.path.clone())) {
                    if let Err(e) = engine::rename(&p, &name) {
                        error(h, &e.to_string())
                    }
                    PostMessageW(h, WM_APP + 3, 0, 0);
                }
            }
        }
        _ => {}
    }
    0
}
pub unsafe fn mode(mode: u32) {
    thumbnails::reset(0);
    let l = list();
    SendMessageW(l, LVM_SETVIEW, mode as usize, 0);
    let images = SendMessageW(l, LVM_GETIMAGELIST, LVSIL_NORMAL as usize, 0) as HIMAGELIST;
    if ImageList_GetImageCount(images) > 6 {
        ImageList_SetImageCount(images, 6);
    }
}
pub unsafe fn editing() -> bool {
    SendMessageW(list(), LVM_GETEDITCONTROL, 0, 0) != 0
}
pub unsafe fn rename() {
    let l = list();
    let i = SendMessageW(l, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
    if i >= 0 {
        SetFocus(l);
        SendMessageW(l, LVM_EDITLABELW, i as usize, 0);
    }
}

pub unsafe fn large(extra: bool) {
    let l = list();
    let dpi = state(|s| s.dpi);
    let n = ((if extra { 192 } else { 96 }) * dpi / 96).min(384);
    let images = icons(n);
    if images == 0 as HIMAGELIST {
        return;
    }
    SendMessageW(l, WM_SETREDRAW, 0, 0);
    mode(LV_VIEW_DETAILS);
    let previous =
        SendMessageW(l, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, images as isize) as HIMAGELIST;
    if previous != 0 as HIMAGELIST {
        ImageList_Destroy(previous);
    }
    thumbnails::reset(n as u32);
    SendMessageW(l, LVM_SETVIEW, LV_VIEW_ICON as usize, 0);
    let spacing = ((n + 52 * dpi / 96) << 16) | (n + 36 * dpi / 96);
    SendMessageW(l, LVM_SETICONSPACING, 0, spacing as isize);
    SendMessageW(l, LVM_ARRANGE, LVA_DEFAULT as usize, 0);
    SendMessageW(l, WM_SETREDRAW, 1, 0);
    InvalidateRect(l, null(), 0);
}
