use super::*;
use std::{
    io::Read,
    os::windows::fs::MetadataExt,
    sync::mpsc::{self, Receiver},
};
#[derive(Default)]
pub struct Preview {
    pub path: Option<PathBuf>,
    pending: Option<Receiver<Content>>,
    pub content: Option<Content>,
}
pub struct Content {
    pub text: String,
    pub image: usize,
}
impl Drop for Content {
    fn drop(&mut self) {
        if self.image != 0 {
            unsafe { DeleteObject(self.image as _) };
        }
    }
}
fn read_text(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(8192)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.contains(&0) {
        return Option::None;
    }
    Some(String::from_utf8_lossy(&bytes).replace('\t', "    "))
}
fn load(path: &Path) -> Content {
    let mut out = Content {
        text: "Preview unavailable".into(),
        image: 0,
    };
    let Ok(m) = path.metadata() else { return out };
    if m.is_dir() {
        out.text = "File folder".into();
        return out;
    }
    out.text = engine::format_size(m.len());
    if m.file_attributes() & 0x401000 != 0 {
        out.text += "\nOnline-only file";
        return out;
    }
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    if matches!(
        ext.as_str(),
        "txt"
            | "md"
            | "rs"
            | "json"
            | "toml"
            | "xml"
            | "html"
            | "css"
            | "js"
            | "ts"
            | "py"
            | "c"
            | "cpp"
            | "h"
            | "java"
            | "log"
            | "csv"
            | "yml"
            | "yaml"
            | "ini"
            | "ps1"
            | "sh"
            | "svg"
            | "sql"
            | "go"
            | "cs"
            | "tsx"
            | "jsx"
            | "lock"
            | ""
    ) {
        if let Some(text) = read_text(path) {
            out.text += &format!("\n\n{text}");
            return out;
        }
    }
    if let Some(img) = thumbnails::load(path, 640) {
        out.image = view::bitmap(img);
    }
    if out.image == 0 {
        out.text += "\n\nNo thumbnail available."
    }
    out
}
pub unsafe fn preview(h: Handle) {
    if !state(|s| s.pane) {
        return;
    }
    let path = if SendMessageW(
        list(),
        windows_sys::Win32::UI::Controls::LVM_GETSELECTEDCOUNT,
        0,
        0,
    ) == 1
    {
        view::selected().pop()
    } else {
        Option::None
    };
    let dirty = state(|s| {
        let p = &mut s.preview;
        if path != p.path {
            p.path = path.clone();
            p.content = Option::None;
            p.pending = path.map(|path| {
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(load(&path));
                });
                rx
            });
            return true;
        }
        if let Some(data) = p.pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
            p.content = Some(data);
            p.pending = Option::None;
            return true;
        }
        false
    });
    if dirty {
        repaint(h)
    }
}
pub fn width(w: i32) -> i32 {
    (w / 3).clamp(210, 360)
}
pub unsafe fn draw(c: &Surface, p: &Preview, w: i32, height: i32) {
    let pw = width(w);
    let x = w - pw;
    c.fill(rect(x, 139, 1, height - 165), 0xe8e8e8, 0);
    let name = p
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or("Select a file to preview".into());
    c.label(
        rect(x + 16, 152, pw - 32, 30),
        &name,
        16,
        false,
        0x202020,
        false,
    );
    if p.path.is_none() {
        return;
    }
    let mut y = 196;
    if let Some(item) = &p.content {
        if item.image != 0 {
            let mut bm = BITMAP::default();
            GetObjectW(
                item.image as _,
                size_of::<BITMAP>() as i32,
                (&mut bm as *mut BITMAP).cast(),
            );
            let scale = ((pw - 32) as f64 / bm.bmWidth as f64)
                .min((height - 280) as f64 / bm.bmHeight as f64)
                .min(1.);
            let (iw, ih) = (
                (bm.bmWidth as f64 * scale) as i32,
                (bm.bmHeight as f64 * scale) as i32,
            );
            let src = CreateCompatibleDC(c.dc);
            let old = SelectObject(src, item.image as _);
            SetStretchBltMode(c.dc, HALFTONE);
            StretchBlt(
                c.dc,
                x + (pw - iw) / 2,
                y,
                iw,
                ih,
                src,
                0,
                0,
                bm.bmWidth,
                bm.bmHeight,
                SRCCOPY,
            );
            SelectObject(src, old);
            DeleteDC(src);
            y += ih + 14;
        }
    }
    let text = p.content.as_ref().map_or("Loading…", |t| &t.text);
    let f = font(14, false);
    let old = SelectObject(c.dc, f);
    DrawTextW(
        c.dc,
        wide(text).as_ptr(),
        -1,
        &mut rect(x + 16, y, pw - 32, height - y - 40),
        DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL,
    );
    SelectObject(c.dc, old);
    DeleteObject(f);
}
