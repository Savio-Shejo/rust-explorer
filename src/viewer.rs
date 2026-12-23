use super::*;
use document::{Body, Document};
use std::sync::mpsc::{self, Receiver};

pub struct Viewer {
    pub path: PathBuf,
    dark: bool,
    page: u32,
    doc: Option<Document>,
    loading: Option<Receiver<Document>>,
    x: i32,
    y: i32,
    zoom: i32,
    max_x: i32,
    max_y: i32,
}
impl Viewer {
    fn request(&mut self, page: u32) {
        let path = self.path.clone();
        self.page = page;
        self.doc = Option::None;
        self.x = 0;
        self.y = 0;
        let dark = self.dark;
        let (tx, rx) = mpsc::channel();
        self.loading = Some(rx);
        std::thread::spawn(move || {
            let mut doc = document::load(&path, page);
            if let Body::Picture(img) = &mut doc.body {
                for pixel in img.pixels_mut() {
                    let a = pixel[3] as u32;
                    pixel.0.swap(0, 2);
                    for ch in &mut pixel.0[..3] {
                        *ch = ((*ch as u32 * a + (if dark { 32 } else { 255 }) * (255 - a)) / 255)
                            as u8
                    }
                }
            }
            let _ = tx.send(doc);
        });
    }
    fn advance(&mut self, delta: i32) {
        let pages = self.doc.as_ref().map_or(1, |d| d.pages);
        let next = self.page.saturating_add_signed(delta);
        if next < pages && next != self.page {
            self.request(next)
        }
    }
}
pub fn active() -> bool {
    state(|s| s.viewer.is_some())
}
pub fn ready() -> bool {
    state(|s| s.viewer.as_ref().is_some_and(|v| v.doc.is_some()))
}
pub unsafe fn open(h: Handle, path: PathBuf) {
    let mut v = Viewer {
        path,
        dark: state(|s| s.dark),
        page: 0,
        doc: Option::None,
        loading: Option::None,
        x: 0,
        y: 0,
        zoom: 100,
        max_x: 0,
        max_y: 0,
    };
    v.request(0);
    SetWindowTextW(
        h,
        wide(&format!(
            "{} - Rust Explorer",
            v.path.file_name().unwrap_or_default().to_string_lossy()
        ))
        .as_ptr(),
    );
    state(|s| s.viewer = Some(v));
    SetFocus(h);
    for control in [list(), edits().0, edits().1] {
        ShowWindow(control, SW_HIDE);
    }
    repaint(h)
}
pub unsafe fn close(h: Handle) {
    state(|s| s.viewer = Option::None);
    for control in [list(), edits().0, edits().1] {
        ShowWindow(control, SW_SHOW);
    }
    layout(h);
    fields(h)
}
pub unsafe fn tick(h: Handle) {
    if let Some(result) = state(|s| s.job.as_ref().and_then(|r| r.try_recv().ok())) {
        state(|s| s.job = Option::None);
        if let Err(e) = result {
            error(h, &e.to_string());
        }
    }
    let dirty = state(|s| {
        let Some(v) = &mut s.viewer else { return false };
        let Some(rx) = &v.loading else { return false };
        match rx.try_recv() {
            Ok(doc) => v.doc = Some(doc),
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => {
                v.doc = Some(Document {
                    title: "Preview unavailable".into(),
                    body: Body::Text(vec!["The file reader could not decode this file.".into()]),
                    pages: 1,
                })
            }
        }
        v.loading = Option::None;
        true
    });
    if dirty {
        repaint(h)
    }
}
pub unsafe fn control(h: Handle, a: Action) -> bool {
    if !active() {
        return false;
    }
    match a {
        Min | Max | Quit | Theme => return false,
        Add | Close(_) | Tab(_) => {
            close(h);
            return false;
        }
        Back => close(h),
        External => {
            let p = state(|s| s.viewer.as_ref().unwrap().path.clone());
            actions::external(h, p)
        }
        _ => state(|s| {
            let v = s.viewer.as_mut().unwrap();
            match a {
                Page(delta) => v.advance(delta),
                Zoom(delta) => {
                    v.zoom = if delta == 0 {
                        100
                    } else {
                        (v.zoom + delta).clamp(50, 500)
                    };
                    v.x = 0;
                    v.y = 0;
                }
                Pan(x, y) => {
                    if y > 0
                        && v.max_y == 0
                        && matches!(v.doc.as_ref().map(|d| &d.body), Some(Body::Picture(_)))
                    {
                        v.advance(1)
                    } else if y < 0
                        && v.max_y == 0
                        && matches!(v.doc.as_ref().map(|d| &d.body), Some(Body::Picture(_)))
                    {
                        v.advance(-1)
                    } else {
                        v.x = v.x.saturating_add(x).clamp(0, v.max_x);
                        v.y = v.y.saturating_add(y).clamp(0, v.max_y)
                    }
                }
                _ => {}
            }
        }),
    }
    repaint(h);
    true
}
pub unsafe fn key(h: Handle, k: u16, ctrl: bool) -> bool {
    let a = match k {
        VK_ESCAPE | VK_BACK => Back,
        0x57 if ctrl => Back,
        VK_PRIOR => Page(-1),
        VK_NEXT => Page(1),
        VK_LEFT => Pan(-140, 0),
        VK_RIGHT => Pan(140, 0),
        VK_UP => Pan(0, -56),
        VK_DOWN => Pan(0, 56),
        VK_HOME => Pan(i32::MIN, i32::MIN),
        VK_END => Pan(0, i32::MAX),
        VK_ADD | VK_OEM_PLUS => Zoom(25),
        VK_SUBTRACT | VK_OEM_MINUS => Zoom(-25),
        0x30 => Zoom(0),
        VK_F4 | VK_MENU => return false,
        _ => return true,
    };
    control(h, a)
}
fn column(mut index: u32) -> String {
    let mut name = String::new();
    loop {
        name.insert(0, (b'A' + (index % 26) as u8) as char);
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    name
}
pub unsafe fn draw(c: &mut Surface, v: &mut Viewer, w: i32, h: i32) {
    let fg = 0x202020;
    c.fill(rect(0, 40, w, h - 40), 0xf9f9f9, 0);
    c.button(rect(8, 49, 38, 34), Back, "\u{e72b}", "");
    c.label(
        rect(52, 49, w - 510, 34),
        &v.path.file_name().unwrap_or_default().to_string_lossy(),
        15,
        false,
        fg,
        false,
    );
    let x = w - 445;
    let pages = v.doc.as_ref().map_or(1, |d| d.pages);
    if pages > 1 {
        c.button(rect(x, 49, 34, 34), Page(-1), "\u{e76b}", "");
        c.label(
            rect(x + 34, 49, 88, 34),
            &format!("{} / {}", v.page + 1, pages),
            14,
            false,
            fg,
            true,
        );
        c.button(rect(x + 122, 49, 34, 34), Page(1), "\u{e76c}", "");
    }
    c.button(rect(w - 280, 49, 34, 34), Zoom(-25), "\u{e738}", "");
    c.hits.push((rect(w - 246, 49, 65, 34), Zoom(0)));
    c.label(
        rect(w - 246, 49, 65, 34),
        &format!("{}%", v.zoom),
        14,
        false,
        fg,
        true,
    );
    c.button(rect(w - 181, 49, 34, 34), Zoom(25), "\u{e710}", "");
    c.button(
        rect(w - 142, 49, 137, 34),
        External,
        "\u{e8a7}",
        "Open in app",
    );
    let height = (h - 123).max(1);
    let width = w.max(1);
    c.fill(rect(0, 90, w, height), 0xffffff, 0);
    let Some(d) = &v.doc else {
        c.label(rect(0, h / 2, w, 32), "Loading…", 16, false, fg, true);
        return;
    };
    let cell = 155 * v.zoom / 100;
    let line = 30 * v.zoom / 100;
    let fs = 14 * v.zoom / 100;
    let saved = SaveDC(c.dc);
    IntersectClipRect(c.dc, 0, 90, width, 90 + height);
    match &d.body {
        Body::Picture(img) => {
            let (iw, ih) = (img.width() as i32, img.height() as i32);
            let scale = ((width - 24).max(1) as f64 / iw as f64)
                .min((height - 24).max(1) as f64 / ih as f64)
                .min(1.)
                * v.zoom as f64
                / 100.;
            let (dw, dh) = (
                (iw as f64 * scale).round() as i32,
                (ih as f64 * scale).round() as i32,
            );
            v.max_x = (dw - width).max(0);
            v.max_y = (dh - height).max(0);
            v.x = v.x.min(v.max_x);
            v.y = v.y.min(v.max_y);
            let mut info = BITMAPINFO::default();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: iw,
                biHeight: -ih,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            };
            SetStretchBltMode(c.dc, HALFTONE);
            StretchDIBits(
                c.dc,
                ((width - dw) / 2).max(0) - v.x,
                90 + ((height - dh) / 2).max(0) - v.y,
                dw,
                dh,
                0,
                0,
                iw,
                ih,
                img.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
        Body::Grid(rows, top, left) => {
            let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
            v.max_y = ((rows.len() as i32 + 1) * line - height).max(0);
            v.max_x =
                (columns as i64 * cell as i64 + 58 - width as i64).clamp(0, i32::MAX as i64) as i32;
            v.x = v.x.min(v.max_x);
            v.y = v.y.min(v.max_y);
            let first = (v.y / line) as usize;
            let last = (first + (height / line + 2) as usize).min(rows.len());
            let start = (v.x / cell) as usize;
            let end = (start + (width / cell + 2) as usize).min(columns);
            c.fill(rect(0, 90, width, height), 0xe8e8e8, 0);
            for i in first..last {
                let y = 90 + line + i as i32 * line - v.y;
                for j in start..end {
                    let x = 58 + j as i32 * cell - v.x;
                    c.fill(rect(x, y, cell - 1, line - 1), 0xffffff, 0);
                    if let Some(value) = rows[i].get(j) {
                        c.label(
                            rect(x + 8, y, cell - 14, line - 1),
                            value,
                            fs,
                            false,
                            fg,
                            false,
                        )
                    }
                }
                c.fill(rect(0, y, 57, line - 1), 0xf9f9f9, 0);
                c.label(
                    rect(0, y, 57, line),
                    &(top + 1 + i as u32).to_string(),
                    fs,
                    false,
                    fg,
                    true,
                );
            }
            c.fill(rect(0, 90, width, line - 1), 0xf9f9f9, 0);
            for j in start..end {
                let x = 58 + j as i32 * cell - v.x;
                c.label(
                    rect(x, 90, cell, line),
                    &column(left + j as u32),
                    fs,
                    false,
                    fg,
                    true,
                );
            }
            c.fill(rect(0, 90, 58, line), 0xf9f9f9, 0);
        }
        Body::Text(lines) => {
            let lh = 24 * v.zoom / 100;
            v.max_y = (lines.len() as i32 * lh + 24 - height).max(0);
            v.max_x =
                (lines.iter().map(|s| s.len()).max().unwrap_or(0) as i32 * fs + 32 - width).max(0);
            v.x = v.x.min(v.max_x);
            v.y = v.y.min(v.max_y);
            let first = (v.y / lh) as usize;
            for (i, s) in lines
                .iter()
                .enumerate()
                .skip(first)
                .take((height / lh + 2) as usize)
            {
                c.label(
                    rect(18 - v.x, 100 + i as i32 * lh - v.y, width + v.max_x, lh),
                    s,
                    fs,
                    false,
                    fg,
                    false,
                )
            }
        }
    }
    RestoreDC(c.dc, saved);
    c.label(
        rect(14, h - 32, w - 430, 32),
        &d.title,
        13,
        false,
        fg,
        false,
    );
    c.label(
        rect(w - 410, h - 32, 402, 32),
        "Read only    ·    Arrow keys to pan    ·    Esc to return",
        13,
        false,
        0x606060,
        true,
    );
}
