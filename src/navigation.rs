use super::*;
pub const HOME: &str = "Home";
pub const PC: &str = "This PC";
pub const NETWORK: &str = "Network";
pub const TRASH: &str = "Trash";
#[derive(Default)]
pub struct TabData {
    pub path: String,
    pub name: String,
    pub back: Vec<String>,
    pub forward: Vec<String>,
    pub rows: Vec<engine::Row>,
    pub worker: Option<engine::Worker>,
    pub query: String,
    pub hidden: bool,
    pub col: i32,
    pub reverse: bool,
    pub auto_sort: bool,
    pub edit: Option<PathBuf>,
    pub message: String,
    pub watch: Option<engine::Watch>,
    pub pending: Option<Vec<engine::Row>>,
    pub since: Option<std::time::Instant>,
}
pub fn tab<T>(f: impl FnOnce(&mut TabData) -> T) -> T {
    state(|s| f(&mut s.tabs[s.active]))
}
pub fn list() -> Handle {
    state(|s| s.list)
}
pub fn searching() -> bool {
    tab(|t| !t.query.is_empty())
}
pub fn virtual_folder() -> bool {
    tab(|t| matches!(t.path.as_str(), HOME | PC | NETWORK | TRASH))
}
fn show_hidden() -> bool {
    use windows_sys::Win32::System::Registry::*;
    let mut value = 0u32;
    let mut len = 4;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced").as_ptr(),
            wide("Hidden").as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut len,
        );
    }
    value == 1
}
pub unsafe fn add(h: Handle, path: &str) {
    let i = state(|s| {
        s.tabs.push(TabData {
            path: path.into(),
            hidden: show_hidden(),
            ..Default::default()
        });
        s.tabs.len() - 1
    });
    state(|s| s.active = i);
    reload(h);
}
pub unsafe fn fields(h: Handle) {
    let (path, name, query) = tab(|t| (t.path.clone(), t.name.clone(), t.query.clone()));
    update_fields(h, &path, &name);
    SetWindowTextW(edits().1, wide(&query).as_ptr());
    view::column();
    SetFocus(list());
    repaint(h)
}
pub unsafe fn select(h: Handle, i: usize) {
    if i >= state(|s| s.tabs.len()) {
        return;
    }
    state(|s| s.active = i);
    view::count(true);
    fields(h);
    sync(h);
}
pub unsafe fn navigate(h: Handle, path: String) {
    tab(|t| {
        if t.path != path {
            t.back.push(std::mem::replace(&mut t.path, path));
            t.forward.clear()
        }
        t.query.clear()
    });
    reload(h)
}
pub unsafe fn reload(h: Handle) {
    let places = state(|s| {
        s.places
            .iter()
            .skip(2)
            .take(6)
            .map(|p| (p.0.to_owned(), p.2.clone()))
            .collect()
    });
    tab(|t| {
        t.name = Path::new(&t.path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| t.path.clone());
        t.watch = if t.query.is_empty() {
            engine::Watch::open(&t.path)
        } else {
            Option::None
        };
        t.pending = Option::None;
        t.since = Option::None;
        t.rows.clear();
        t.message.clear();
        t.edit = Option::None;
        t.worker = Some(engine::scan(
            t.path.clone(),
            places,
            t.query.clone(),
            t.hidden,
            h as usize,
        ));
    });
    state(|s| {
        s.status = "Loading…".into();
        s.preview = Default::default()
    });
    view::count(true);
    fields(h);
}
pub unsafe fn sync(h: Handle) {
    if state(|s| s.tabs.is_empty()) {
        return;
    }
    if let Some(result) = state(|s| s.job.as_ref().and_then(|r| r.try_recv().ok())) {
        state(|s| s.job = Option::None);
        if let Err(e) = result {
            if !state(|s| s.smoke) {
                error(h, &e.to_string())
            }
        }
        reload(h);
    }
    if !view::editing() && state(|s| s.job.is_none()) {
        tab(|t| {
            if t.watch.as_ref().is_some_and(|w| w.changed()) {
                t.since = Some(std::time::Instant::now())
            }
            if t.worker.is_none() && t.since.is_some_and(|ts| ts.elapsed().as_millis() > 175) {
                t.since = Option::None;
                t.pending = Some(vec![]);
                t.worker = Some(engine::scan(
                    t.path.clone(),
                    vec![],
                    String::new(),
                    t.hidden,
                    h as usize,
                ))
            }
        });
    }
    let (mut changed, mut finished) = (false, false);
    tab(|t| {
        if let Some(worker) = &t.worker {
            for _ in 0..8 {
                match worker.rx.try_recv() {
                    Ok(Ok(mut rows)) => {
                        if let Some(buf) = &mut t.pending {
                            buf.append(&mut rows)
                        } else {
                            t.rows.append(&mut rows);
                            changed = true
                        }
                    }
                    Ok(Err(e)) => t.message = e.to_string(),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(_) => {
                        finished = true;
                        break;
                    }
                }
            }
        }
        if finished {
            t.worker = Option::None;
        }
    });
    if changed {
        view::count(false)
    }
    if finished {
        if let Some(rows) = tab(|t| t.pending.take()) {
            let selected = view::selected()
                .into_iter()
                .collect::<std::collections::HashSet<_>>();
            view::mark(usize::MAX, false);
            tab(|t| t.rows = rows);
            view::count(false);
            view::sort(-1);
            if !selected.is_empty() {
                let indices = tab(|t| {
                    t.rows
                        .iter()
                        .enumerate()
                        .filter_map(|(i, r)| selected.contains(&r.path).then_some(i))
                        .collect::<Vec<_>>()
                });
                for i in indices {
                    view::mark(i, true)
                }
            }
        } else {
            view::sort(-1);
        }
        let edit = tab(|t| {
            let p = t.edit.take()?;
            t.rows.iter().position(|r| r.path == p)
        });
        if let Some(i) = edit {
            view::mark(i, true);
            view::rename()
        }
    }
    let k = SendMessageW(
        list(),
        windows_sys::Win32::UI::Controls::LVM_GETSELECTEDCOUNT,
        0,
        0,
    );
    let mut status = tab(|t| {
        if !t.message.is_empty() {
            return t.message.clone();
        }
        let n = t.rows.len();
        let mut status = format!(
            "{n} {}",
            if !t.query.is_empty() {
                "matches"
            } else if n == 1 {
                "item"
            } else {
                "items"
            }
        );
        if t.worker.is_some() {
            status += "    |    Loading…"
        } else if t.path == NETWORK && n == 0 {
            status += "    |    No mapped drives. Enter a network path in the address bar."
        } else if t.path == TRASH {
            status += "    |    Right-click to restore"
        }
        if k > 0 {
            status += &format!("    |    {k} selected")
        }
        if t.auto_sort {
            status += "    |    Auto sort by type and name";
        }
        status
    });
    if state(|s| s.job.is_some()) {
        status += "    |    Working…"
    }
    if state(|s| {
        if status == s.status {
            false
        } else {
            s.status = status;
            true
        }
    }) {
        repaint(h)
    }
    features::preview(h);
}
pub fn places() -> Vec<(&'static str, &'static str, String)> {
    let mut places = vec![
        ("Home", "\u{e80f}", HOME.into()),
        ("This PC", "\u{e7f8}", PC.into()),
    ];
    let profile = std::env::var("USERPROFILE").unwrap_or_default();
    use windows_sys::Win32::System::Registry::*;
    for (label, g, key) in [
        ("Desktop", "\u{e7f4}", "Desktop"),
        (
            "Downloads",
            "\u{e896}",
            "{374DE290-123F-4565-9164-39C4925E467B}",
        ),
        ("Documents", "\u{e8a5}", "Personal"),
        ("Pictures", "\u{eb9f}", "My Pictures"),
        ("Music", "\u{e8d6}", "My Music"),
        ("Videos", "\u{e714}", "My Video"),
    ] {
        let mut buf = [0u16; 4096];
        let mut len = 8192u32;
        let code = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                wide(r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders")
                    .as_ptr(),
                wide(key).as_ptr(),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                null_mut(),
                buf.as_mut_ptr().cast(),
                &mut len,
            )
        };
        let path = if code == 0 {
            String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)])
        } else {
            format!("{profile}\\{label}")
        };
        places.push((label, g, path));
    }
    places.push(("Trash", "\u{e74d}", TRASH.into()));
    places.push(("Network", "\u{e968}", NETWORK.into()));
    places
}
