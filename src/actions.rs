use super::*;
use std::{
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
};
use windows_sys::Win32::System::{DataExchange::*, Memory::*};
use windows_sys::Win32::UI::Controls::*;
unsafe fn clipboard(h: Handle, paths: Option<&[PathBuf]>) -> io::Result<Vec<PathBuf>> {
    if OpenClipboard(h) == 0 {
        return Err(io::Error::last_os_error());
    }
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }
    let _guard = Guard;
    if let Some(paths) = paths {
        let mem = encode_drop(paths)?;
        if EmptyClipboard() == 0 || SetClipboardData(15, mem).is_null() {
            GlobalFree(mem);
            return Err(io::Error::last_os_error());
        }
        return Ok(vec![]);
    }
    let mem = GetClipboardData(15);
    decode_drop(mem)
}
pub unsafe fn encode_drop(paths: &[PathBuf]) -> io::Result<HANDLE> {
    let mut words = vec![0u16; 10];
    words[0] = 20;
    words[8] = 1;
    for p in paths {
        words.extend(p.as_os_str().encode_wide());
        words.push(0)
    }
    words.push(0);
    let mem = GlobalAlloc(GMEM_MOVEABLE, words.len() * 2);
    if mem.is_null() {
        return Err(io::Error::last_os_error());
    }
    let ptr = GlobalLock(mem);
    if ptr.is_null() {
        GlobalFree(mem);
        return Err(io::Error::last_os_error());
    }
    std::ptr::copy_nonoverlapping(words.as_ptr(), ptr.cast(), words.len());
    GlobalUnlock(mem);
    Ok(mem)
}
pub unsafe fn decode_drop(mem: HANDLE) -> io::Result<Vec<PathBuf>> {
    if mem.is_null() {
        return Err(io::Error::other("Copy files to the clipboard first"));
    }
    let size = GlobalSize(mem);
    if !(22..=16777216).contains(&size) {
        return Err(io::Error::other("Invalid clipboard data"));
    }
    let ptr = GlobalLock(mem);
    if ptr.is_null() {
        return Err(io::Error::last_os_error());
    }
    let data = std::slice::from_raw_parts(ptr as *const u8, size).to_vec();
    GlobalUnlock(mem);
    let offset = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
    if offset < 20 || offset >= size || data[16] == 0 {
        return Err(io::Error::other("Unsupported clipboard format"));
    }
    let words = data[offset..]
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect::<Vec<_>>();
    Ok(words
        .split(|c| *c == 0)
        .take_while(|s| !s.is_empty())
        .map(|s| PathBuf::from(std::ffi::OsString::from_wide(s)))
        .filter(|p| p.is_absolute())
        .collect())
}
pub unsafe fn task(h: Handle, job: impl FnOnce() -> io::Result<()> + Send + 'static) {
    if state(|s| s.job.is_some()) {
        error(h, "Wait for the current file operation to finish.");
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    state(|s| s.job = Some(rx));
    std::thread::spawn(move || {
        let _ = tx.send(job());
    });
}
fn is_video(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp4"
            | "m4v"
            | "mkv"
            | "mov"
            | "avi"
            | "webm"
            | "wmv"
            | "flv"
            | "mpg"
            | "mpeg"
            | "mpe"
            | "m2v"
            | "mpv"
            | "3gp"
            | "3g2"
            | "ogv"
            | "mts"
            | "m2ts"
            | "vob"
            | "asf"
            | "divx"
            | "f4v"
            | "mxf"
            | "hevc"
    )
}

fn launch(path: PathBuf, choose: bool) -> io::Result<()> {
    use windows::{Storage::StorageFile, System::Launcher, Win32::System::WinRT::*, core::HSTRING};
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED).map_err(io::Error::other)?;
    }
    let result = (|| -> windows::core::Result<bool> {
        let path = std::path::absolute(path)?;
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
        if choose {
            let options = windows::System::LauncherOptions::new()?;
            options.SetDisplayApplicationPicker(true)?;
            return Launcher::LaunchFileWithOptionsAsync(&file, &options)?.join();
        }
        Launcher::LaunchFileAsync(&file)?.join()
    })();
    unsafe {
        RoUninitialize();
    }
    match result {
        Ok(true) => Ok(()),
        Ok(false) if choose => Ok(()), // The user dismissed the picker.
        Ok(false) => Err(io::Error::other("Windows could not open this file.")),
        Err(e) => Err(io::Error::other(e.to_string())),
    }
}
pub unsafe fn external(h: Handle, p: PathBuf) {
    task(h, move || launch(p, false))
}
pub unsafe fn open_file(h: Handle, p: PathBuf) {
    if is_video(&p) {
        task(h, move || launch(p, true))
    } else {
        viewer::open(h, p)
    }
}
unsafe fn open(h: Handle, p: PathBuf, reveal: bool) {
    if reveal {
        if let Some(parent) = p.parent() {
            navigate(h, parent.display().to_string())
        }
    } else if p.is_dir() {
        navigate(h, p.display().to_string())
    } else {
        open_file(h, p)
    }
}
pub unsafe fn context(h: Handle) {
    let mut actions: Vec<(&str, Action)> = if view::selected().is_empty() {
        vec![
            ("New folder", New),
            ("Paste", Paste),
            ("Refresh", Refresh),
            ("View", View),
            ("Sort", Sort),
        ]
    } else if tab(|t| t.path == TRASH) {
        vec![("Restore", Restore)]
    } else {
        vec![
            ("Open", OpenHit),
            ("Open in default app", External),
            ("Open containing folder", Reveal),
            ("Cut", Cut),
            ("Copy", Copy),
            ("Rename", Rename),
            ("Delete", Delete),
            ("Properties", Properties),
        ]
    };
    actions.push((
        if tab(|t| t.auto_sort) {
            "Turn off auto sort"
        } else {
            "Auto sort by type and name"
        },
        AutoSort,
    ));
    let names = actions.iter().map(|p| p.0).collect::<Vec<_>>();
    let i = popup(h, &names);
    if i > 0 {
        dispatch(h, actions[i - 1].1)
    }
}
pub unsafe fn run(h: Handle, a: Action) -> io::Result<()> {
    let (addr, q) = edits();
    let path = tab(|t| t.path.clone());
    if (a == Quit || matches!(a, Close(_)) && state(|s| s.tabs.len() == 1))
        && state(|s| s.job.is_some())
    {
        return Err(io::Error::other(
            "Wait for the current file operation to finish.",
        ));
    }
    if path == TRASH
        && matches!(
            a,
            OpenHit | External | Reveal | Delete | Copy | Cut | Rename | Paste | New
        )
    {
        return Err(io::Error::other("Right-click an item and choose Restore."));
    }
    match a {
        Theme => {
            state(|s| s.dark = !s.dark);
            theme::apply(h);
            if !state(|s| s.smoke) {
                theme::save(state(|s| s.dark))
            }
        }
        Pane => {
            state(|s| {
                s.pane = !s.pane;
                s.preview = Default::default()
            });
            layout(h);
            features::preview(h)
        }
        Tab(i) => select(h, i),
        Add => add(h, HOME),
        Close(i) => {
            let next = state(|s| {
                if i < s.tabs.len() {
                    s.tabs.remove(i);
                }
                if i < s.active {
                    s.active -= 1
                }
                s.active.min(s.tabs.len().saturating_sub(1))
            });
            if state(|s| s.tabs.is_empty()) {
                DestroyWindow(h);
            } else {
                select(h, next)
            }
        }
        Min => {
            ShowWindow(h, SW_MINIMIZE);
        }
        Max => {
            ShowWindow(
                h,
                if IsZoomed(h) != 0 {
                    SW_RESTORE
                } else {
                    SW_MAXIMIZE
                },
            );
        }
        Quit => {
            DestroyWindow(h);
        }
        Place(i) => navigate(h, state(|s| s.places[i].2.clone())),
        Address => {
            let raw = read_edit(addr);
            let text = raw.trim().trim_matches('"');
            if let Some(s) = state(|s| {
                s.places
                    .iter()
                    .find(|p| p.0.eq_ignore_ascii_case(text))
                    .map(|p| p.2.clone())
            }) {
                navigate(h, s)
            } else {
                let mut p = PathBuf::from(text);
                if !p.is_absolute() && !virtual_folder() {
                    p = PathBuf::from(path).join(p)
                }
                if !p.exists() {
                    return Err(io::Error::other("Location not found"));
                }
                open(h, p, false)
            }
        }
        Search => {
            tab(|t| t.query = read_edit(q).trim().into());
            reload(h)
        }
        Back if searching() => {
            tab(|t| t.query.clear());
            reload(h)
        }
        Back | Forward => {
            let changed = tab(|t| {
                let target = if a == Back {
                    t.back.pop()
                } else {
                    t.forward.pop()
                };
                if let Some(p) = target {
                    let old = std::mem::replace(&mut t.path, p);
                    if a == Back {
                        t.forward.push(old)
                    } else {
                        t.back.push(old)
                    }
                    t.query.clear();
                    true
                } else {
                    false
                }
            });
            if changed {
                reload(h)
            }
        }
        Up => navigate(
            h,
            Path::new(&path)
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or(PC.into()),
        ),
        Refresh => reload(h),
        External => {
            if let Some(p) = view::selected().into_iter().next() {
                if p.is_file() {
                    external(h, p)
                } else {
                    open(h, p, false)
                }
            }
        }
        OpenHit | Reveal => {
            if let Some(p) = view::selected().into_iter().next() {
                open(h, p, a == Reveal)
            }
        }
        AutoSort => {
            tab(|t| t.auto_sort = !t.auto_sort);
            view::sort(-1);
            repaint(h);
        }
        Sort => {
            let id = popup(
                h,
                &["Name", "Date modified", "Type", "Size", "Reverse order"],
            );
            if id == 5 {
                tab(|t| {
                    if t.auto_sort {
                        t.col = 2;
                        t.reverse = false;
                        t.auto_sort = false;
                    }
                    t.reverse = !t.reverse;
                });
                repaint(h);
                view::sort(-1)
            } else if id > 0 {
                view::sort(id as i32 - 1)
            }
        }
        Details => view::mode(LV_VIEW_DETAILS),
        Icons => view::large(false),
        View => match popup(
            h,
            &[
                "Extra large icons",
                "Large icons",
                "Small icons",
                "List",
                "Details",
                "Toggle hidden files",
                "Preview pane",
            ],
        ) {
            1 => view::large(true),
            2 => view::large(false),
            3 => view::mode(LV_VIEW_SMALLICON),
            4 => view::mode(LV_VIEW_LIST),
            5 => view::mode(LV_VIEW_DETAILS),
            6 => {
                tab(|t| t.hidden = !t.hidden);
                reload(h)
            }
            7 => run(h, Pane)?,
            _ => {}
        },
        More => match popup(
            h,
            &[
                "Select all",
                "Properties",
                "Duplicate tab",
                "Refresh",
                "Toggle theme",
            ],
        ) {
            1 => view::mark(usize::MAX, true),
            2 => run(h, Properties)?,
            3 => add(h, &path),
            4 => reload(h),
            5 => run(h, Theme)?,
            _ => {}
        },
        Properties => {
            if let Some(p) = view::selected().first() {
                let m = p.metadata()?;
                let info = format!(
                    "{}\n\n{} ({} bytes)\nRead only    {}",
                    p.display(),
                    engine::format_size(m.len()),
                    m.len(),
                    m.permissions().readonly()
                );
                MessageBoxW(h, wide(&info).as_ptr(), wide("Properties").as_ptr(), MB_OK);
            }
        }
        New | Paste if virtual_folder() || searching() => {
            return Err(io::Error::other("Open a destination folder first."));
        }
        New => {
            for i in 1..10001 {
                let name = if i == 1 {
                    "New folder".into()
                } else {
                    format!("New folder ({i})")
                };
                let p = Path::new(&path).join(name);
                match std::fs::create_dir(&p) {
                    Ok(()) => {
                        reload(h);
                        tab(|t| t.edit = Some(p));
                        break;
                    }
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e),
                }
            }
        }
        Rename if !virtual_folder() => view::rename(),
        Cut | Copy => {
            let files = view::selected();
            if !files.is_empty() {
                clipboard(h, Some(&files))?;
                state(|s| {
                    s.cut = if a == Cut {
                        GetClipboardSequenceNumber()
                    } else {
                        0
                    }
                })
            }
        }
        Paste => {
            let files = clipboard(h, Option::None)?;
            let cut = state(|s| s.cut != 0 && s.cut == GetClipboardSequenceNumber());
            task(h, move || {
                for p in files {
                    engine::transfer(&p, Path::new(&path), cut)?
                }
                Ok(())
            })
        }
        Delete | Restore => {
            if virtual_folder() && a == Delete {
                return Ok(());
            }
            let files = view::selected();
            if files.is_empty() {
                return Ok(());
            }
            if a==Delete&&MessageBoxW(h,wide(&format!("Move {} item(s) to Rust Explorer Trash? You can restore them from the sidebar.",files.len())).as_ptr(),wide("Move to Trash").as_ptr(),MB_YESNO|MB_DEFBUTTON2)!=IDYES{return Ok(())}
            task(h, move || {
                for p in files {
                    if a == Restore {
                        engine::restore(&p)?
                    } else {
                        engine::remove(&p)?
                    }
                }
                Ok(())
            })
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn video_picker_only_for_video_extensions() {
        for name in [
            "Rust-Explorer-Voice.mp4",
            "My clip.Mp4",
            "movie.MKV",
            "clip.mov",
            "demo.webm",
        ] {
            assert!(is_video(Path::new(name)));
        }
        for name in [
            "clip.mp4.txt",
            "x.pdf",
            "photo.png",
            "budget.xlsx",
            "app.ts",
            "README",
        ] {
            assert!(!is_video(Path::new(name)));
        }
    }
    #[test]
    fn file_drop_roundtrip() {
        let files = [
            PathBuf::from(r"C:\example\résumé.txt"),
            PathBuf::from(r"D:\photos\東京.jpg"),
        ];
        unsafe {
            let mem = encode_drop(&files).unwrap();
            assert_eq!(decode_drop(mem).unwrap(), files);
            GlobalFree(mem);
        }
    }
}
