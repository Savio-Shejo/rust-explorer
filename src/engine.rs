use super::*;
use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    sync::{Arc, mpsc},
    time::SystemTime,
};
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};

pub fn format_size(bytes: u64) -> String {
    const MB: u64 = 1024 * 1024;
    const GB: u64 = 1024 * MB;
    if bytes < MB {
        return format!("{} KB", bytes.div_ceil(1024));
    }
    let (unit, label) = if bytes < GB { (MB, "MB") } else { (GB, "GB") };
    let value = format!("{:.2}", bytes as f64 / unit as f64);
    format!(
        "{} {label}",
        value.trim_end_matches('0').trim_end_matches('.')
    )
}

#[derive(Clone)]
pub struct Row {
    pub path: PathBuf,
    pub name: String,
    pub dir: bool,
    pub kind: String,
    pub size: u64,
    pub time: Option<SystemTime>,
    pub key: String,
}
impl Row {
    fn new(path: PathBuf, name: String, meta: Option<fs::Metadata>) -> Self {
        let dir = meta.as_ref().is_none_or(|m| m.is_dir());
        let kind = if dir {
            "File folder".into()
        } else {
            path.extension()
                .map(|s| format!("{} file", s.to_string_lossy().to_uppercase()))
                .unwrap_or("File".into())
        };
        let key = name.to_lowercase();
        Self {
            path,
            name,
            key,
            dir,
            kind,
            size: meta.as_ref().map_or(0, |m| m.len()),
            time: meta.and_then(|m| m.modified().ok()),
        }
    }
    pub fn cell(&self, col: i32, search: bool) -> String {
        match col {
            0 => self.name.clone(),
            1 if search => self
                .path
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            1 => self
                .time
                .map(|t| {
                    chrono::DateTime::<chrono::Local>::from(t)
                        .format("%m/%d/%Y %I:%M %p")
                        .to_string()
                })
                .unwrap_or_default(),
            2 => self.kind.clone(),
            3 if !self.dir => format_size(self.size),
            _ => String::new(),
        }
    }
}
pub fn drives(network: bool) -> Vec<PathBuf> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| PathBuf::from(format!("{}:\\", (b'A' + i) as char)))
        .filter(|p| (unsafe { GetDriveTypeW(wide(&p.to_string_lossy()).as_ptr()) } == 4) == network)
        .collect()
}
#[cfg(test)]
pub fn bin() -> PathBuf {
    std::env::current_dir()
        .unwrap()
        .join("target")
        .join(format!("trash-test-{}", std::process::id()))
}
#[cfg(not(test))]
pub fn bin() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("Windows profile"))
        .join("RustExplorer")
        .join("Trash")
}
pub fn trash_rows() -> io::Result<Vec<Row>> {
    if !bin().exists() {
        return Ok(vec![]);
    }
    let mut rows = vec![];
    for record in bin().read_dir()?.flatten() {
        let item = record.path().join("data");
        if let (Ok(origin), Ok(m)) = (original(&item), item.symlink_metadata()) {
            let name = origin
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            rows.push(Row::new(item, name, Some(m)));
        }
    }
    Ok(rows)
}
pub fn original(path: &Path) -> io::Result<PathBuf> {
    let origin = path.with_file_name("origin");
    if origin.metadata()?.len() > 65536 {
        return Err(io::Error::other("Invalid trash record"));
    }
    let data = fs::read(origin)?;
    use std::os::windows::ffi::OsStringExt;
    Ok(std::ffi::OsString::from_wide(
        &data
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect::<Vec<_>>(),
    )
    .into())
}
fn move_unique(src: &Path, dst: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let w = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    if unsafe {
        windows_sys::Win32::Storage::FileSystem::MoveFileExW(w(src).as_ptr(), w(dst).as_ptr(), 0)
    } == 0
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
pub fn remove(src: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    if src.file_name().is_none() || src.starts_with(bin()) || bin().starts_with(src) {
        return Err(io::Error::other("Protected location"));
    }
    fs::create_dir_all(bin())?;
    let record = bin().join(format!(
        "{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&record)?;
    let data: Vec<u8> = src
        .as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect();
    let result =
        fs::write(record.join("origin"), data).and_then(|_| move_unique(src, &record.join("data")));
    if result.is_err() {
        let _ = fs::remove_file(record.join("origin"));
        let _ = fs::remove_dir(record);
    }
    result
}
pub fn restore(item: &Path) -> io::Result<()> {
    let dst = original(item)?;
    move_unique(item, &dst)?;
    let _ = fs::remove_file(item.with_file_name("origin"));
    let _ = fs::remove_dir(item.parent().unwrap());
    Ok(())
}
pub fn rename(src: &Path, name: &str) -> io::Result<()> {
    if name.is_empty() || name.contains(['\\', '/', ':']) || name.ends_with([' ', '.']) {
        return Err(io::Error::other("Invalid name"));
    }
    move_unique(src, &src.with_file_name(name))
}
pub fn transfer(src: &Path, dst: &Path, cut: bool) -> io::Result<()> {
    let name = src
        .file_name()
        .ok_or_else(|| io::Error::other("Choose a file or folder"))?;
    let target = dst.join(name);
    if cut {
        return move_unique(src, &target);
    }
    let meta = src.symlink_metadata()?;
    if meta.file_attributes() & 0x400 != 0 {
        return Err(io::Error::other("Copying reparse points is not supported"));
    }
    if meta.is_dir() {
        if dst.canonicalize()?.starts_with(src.canonicalize()?) {
            return Err(io::Error::other("Cannot copy into itself"));
        }
        fs::create_dir(&target)?;
        for e in src.read_dir()? {
            transfer(&e?.path(), &target, false)?
        }
    } else {
        let mut from = fs::File::open(src)?;
        let mut to = fs::File::create_new(&target)?;
        io::copy(&mut from, &mut to)?;
    }
    Ok(())
}

pub struct Worker {
    pub rx: mpsc::Receiver<io::Result<Vec<Row>>>,
    _alive: Arc<()>,
}
pub fn scan(
    location: String,
    places: Vec<(String, String)>,
    query: String,
    hidden: bool,
    window: usize,
) -> Worker {
    let alive = Arc::new(());
    let token = Arc::downgrade(&alive);
    let (tx, rx) = mpsc::sync_channel(8);
    std::thread::spawn(move || {
        let result = (|| -> io::Result<Vec<Row>> {
            let term = query.to_lowercase();
            if location == TRASH {
                return Ok(trash_rows()?
                    .into_iter()
                    .filter(|r| r.key.contains(&term))
                    .collect());
            }
            let mut stack = match location.as_str() {
                PC | NETWORK => drives(location == NETWORK),
                HOME if term.is_empty() => {
                    return Ok(places
                        .into_iter()
                        .map(|(n, p)| Row::new(p.into(), n, Option::None))
                        .collect());
                }
                HOME => vec![PathBuf::from(
                    std::env::var_os("USERPROFILE").unwrap_or_default(),
                )],
                _ => vec![PathBuf::from(&location)],
            };
            if matches!(location.as_str(), PC | NETWORK) && term.is_empty() {
                return Ok(stack
                    .into_iter()
                    .map(|p| {
                        let mut row = Row::new(p.clone(), p.display().to_string(), Option::None);
                        row.kind = "Drive".into();
                        row
                    })
                    .collect());
            }
            let mut rows = vec![];
            let mut start = std::time::Instant::now();
            while let Some(dir) = stack.pop() {
                let entries = match dir.read_dir() {
                    Ok(e) => e,
                    Err(_) if !term.is_empty() && dir != Path::new(&location) => continue,
                    Err(e) => return Err(e),
                };
                for entry in entries.flatten() {
                    if token.strong_count() == 0 {
                        return Ok(vec![]);
                    }
                    let Ok(meta) = entry.metadata() else { continue };
                    if meta.file_attributes() & 2 != 0
                        && (!hidden || meta.file_attributes() & 4 != 0)
                    {
                        continue;
                    }
                    if !term.is_empty() && meta.is_dir() && meta.file_attributes() & 0x400 == 0 {
                        stack.push(entry.path())
                    }
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if !term.is_empty() && !name.to_lowercase().contains(&term) {
                        continue;
                    }
                    rows.push(Row::new(entry.path(), name, Some(meta)));
                    if rows.len() >= 2048 || start.elapsed().as_millis() > 50 {
                        if tx.send(Ok(std::mem::take(&mut rows))).is_err() {
                            return Ok(vec![]);
                        }
                        start = std::time::Instant::now();
                    }
                }
            }
            Ok(rows)
        })();
        let _ = tx.send(result);
        drop(tx);
        if window != 0 && token.strong_count() > 0 {
            unsafe {
                PostMessageW(window as Handle, WM_APP + 4, 0, 0);
            }
        }
    });
    Worker { rx, _alive: alive }
}
pub fn sort(rows: &mut [Row], col: i32, descending: bool, search: bool) {
    rows.sort_unstable_by(|a, b| {
        b.dir.cmp(&a.dir).then_with(|| {
            let order = match col {
                1 if search => a.path.parent().cmp(&b.path.parent()),
                1 => a.time.cmp(&b.time),
                2 => a.kind.cmp(&b.kind).then_with(|| a.key.cmp(&b.key)),
                3 => a.size.cmp(&b.size),
                _ => a.key.cmp(&b.key),
            }
            .then_with(|| a.name.cmp(&b.name));
            if descending { order.reverse() } else { order }
        })
    })
}

pub struct Watch(HANDLE);
impl Watch {
    pub fn open(path: &str) -> Option<Self> {
        use windows_sys::Win32::Storage::FileSystem::*;
        if !Path::new(path).is_absolute() || path.starts_with("\\\\") {
            return Option::None;
        }
        let handle = unsafe {
            FindFirstChangeNotificationW(
                wide(path).as_ptr(),
                0,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_LAST_WRITE,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            Option::None
        } else {
            Some(Self(handle))
        }
    }
    pub fn changed(&self) -> bool {
        unsafe {
            if windows_sys::Win32::System::Threading::WaitForSingleObject(self.0, 0)
                != WAIT_OBJECT_0
            {
                return false;
            }
            windows_sys::Win32::Storage::FileSystem::FindNextChangeNotification(self.0);
            true
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Storage::FileSystem::FindCloseChangeNotification(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_size_units_and_sort_order() {
        let mb = 1024 * 1024;
        let gb = 1024 * mb;
        for (bytes, expected) in [
            (0, "0 KB"),
            (1, "1 KB"),
            (1024, "1 KB"),
            (1025, "2 KB"),
            (mb, "1 MB"),
            (mb * 5 / 4, "1.25 MB"),
            (100 * mb, "100 MB"),
            (gb, "1 GB"),
            (gb * 3 / 2, "1.5 GB"),
        ] {
            assert_eq!(format_size(bytes), expected);
        }
        let mut rows = [gb, mb + 1, 1024, mb].map(|size| Row {
            size,
            dir: false,
            ..Row::new(PathBuf::new(), String::new(), Option::None)
        });
        sort(&mut rows, 3, false, false);
        assert_eq!(rows.each_ref().map(|r| r.size), [1024, mb, mb + 1, gb]);
    }
    fn folder(tag: &str) -> PathBuf {
        let p = std::env::current_dir()
            .unwrap()
            .join("target")
            .join(format!("{}-{}", tag, std::process::id()));
        fs::create_dir(&p).unwrap();
        p
    }
    #[test]
    fn nested_search_and_watch() {
        let root = folder("search");
        let watch = Watch::open(root.to_str().unwrap()).unwrap();
        let sub = root.join("sub");
        fs::create_dir(&sub).unwrap();
        let file = sub.join("Résumé.txt");
        fs::write(&file, "text").unwrap();
        let worker = scan(
            root.display().to_string(),
            vec![],
            "RÉSUMÉ".into(),
            false,
            0,
        );
        let results = worker
            .rx
            .iter()
            .flat_map(|r| r.unwrap())
            .collect::<Vec<_>>();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].path, file);
        assert!(watch.changed());
        drop(watch);
        fs::remove_file(file).unwrap();
        fs::remove_dir(sub).unwrap();
        fs::remove_dir(root).unwrap()
    }
    #[test]
    fn copy_move_and_rename_never_overwrite() {
        let root = folder("ops");
        let dest = root.join("copy");
        fs::create_dir(&dest).unwrap();
        let file = root.join("note");
        fs::write(&file, "before").unwrap();
        transfer(&file, &dest, false).unwrap();
        fs::write(&file, "after").unwrap();
        assert!(transfer(&file, &dest, false).is_err());
        assert!(transfer(&file, &dest, true).is_err());
        assert_eq!(fs::read(dest.join("note")).unwrap(), b"before");
        assert!(rename(&file, "../escape").is_err());
        assert!(rename(&file, "copy").is_err());
        rename(&file, "second").unwrap();
        transfer(&root.join("second"), &dest, true).unwrap();
        assert_eq!(fs::read(dest.join("second")).unwrap(), b"after");
        for f in ["note", "second"] {
            fs::remove_file(dest.join(f)).unwrap()
        }
        fs::remove_dir(dest).unwrap();
        fs::remove_dir(root).unwrap()
    }
    #[test]
    fn restore_conflict_preserves_both() {
        let root = folder("recovery");
        let p = root.join("sample");
        fs::write(&p, "saved").unwrap();
        remove(&p).unwrap();
        let item = trash_rows().unwrap().pop().unwrap().path;
        fs::write(&p, "replacement").unwrap();
        assert!(restore(&item).is_err());
        assert_eq!(fs::read(&p).unwrap(), b"replacement");
        fs::remove_file(&p).unwrap();
        restore(&item).unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"saved");
        fs::remove_file(p).unwrap();
        fs::remove_dir(root).unwrap();
        fs::remove_dir(bin()).unwrap()
    }
}
