use super::*;
use std::{
    collections::{HashMap, HashSet},
    os::windows::fs::MetadataExt,
    sync::mpsc,
    time::SystemTime,
};
use windows_sys::Win32::UI::Controls::*;

fn render_pdf(path: &Path, index: u32, n: u32) -> Result<(Vec<u8>, u32)> {
    use windows::{
        Data::Pdf::{PdfDocument, PdfPageRenderOptions},
        Storage::{StorageFile, Streams::*},
        core::HSTRING,
    };
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
    let pdf = PdfDocument::LoadFromFileAsync(&file)?.join()?;
    let count = pdf.PageCount()?;
    let page = pdf.GetPage(index)?;
    let size = page.Size()?;
    let scale = n as f32 / size.Width.max(size.Height);
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationWidth(((size.Width * scale) as u32).clamp(1, n))?;
    options.SetDestinationHeight(((size.Height * scale) as u32).clamp(1, n))?;
    let stream = InMemoryRandomAccessStream::new()?;
    page.RenderWithOptionsToStreamAsync(&stream, &options)?
        .join()?;
    page.Close()?;
    let len = stream.Size()?.min(40 * 1024 * 1024) as u32;
    let buffer = Buffer::Create(len)?;
    let data = stream
        .GetInputStreamAt(0)?
        .ReadAsync(&buffer, len, InputStreamOptions::None)?
        .join()?;
    let mut bytes = vec![0; data.Length()? as usize];
    DataReader::FromBuffer(&data)?.ReadBytes(&mut bytes)?;
    Ok((bytes, count))
}

pub fn pdf(path: &Path, index: u32, n: u32) -> Option<(image::RgbaImage, u32)> {
    use windows::Win32::System::WinRT::*;
    unsafe { RoInitialize(RO_INIT_MULTITHREADED).ok()? }
    let result = render_pdf(path, index, n);
    unsafe { RoUninitialize() }
    let (bytes, count) = result.ok()?;
    Some((image::load_from_memory(&bytes).ok()?.into_rgba8(), count))
}

pub fn load(path: &Path, n: u32) -> Option<image::RgbaImage> {
    let meta = path.metadata().ok()?;
    if meta.file_attributes() & 0x401000 != 0 {
        return Option::None;
    }
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let img = if ext == "pdf" {
        return pdf(path, 0, n).map(|p| p.0);
    } else {
        if !matches!(
            ext.as_str(),
            "jpeg"
                | "jpg"
                | "png"
                | "webp"
                | "bmp"
                | "gif"
                | "ico"
                | "tif"
                | "tiff"
                | "qoi"
                | "ppm"
                | "pgm"
                | "pnm"
                | "pbm"
                | "tga"
        ) || meta.len() > 64 * 1024 * 1024
        {
            return Option::None;
        }
        let mut reader = image::ImageReader::open(path).ok()?;
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(128 * 1024 * 1024);
        limits.max_image_width = Some(12000);
        limits.max_image_height = Some(12000);
        reader.limits(limits);
        use image::ImageDecoder;
        let mut decoder = reader.into_decoder().ok()?;
        let orientation = decoder.orientation().ok();
        let mut img = image::DynamicImage::from_decoder(decoder).ok()?;
        if let Some(o) = orientation {
            img.apply_orientation(o)
        }
        img
    };
    if img.width() <= n && img.height() <= n {
        Some(img.into_rgba8())
    } else {
        Some(img.thumbnail(n, n).into_rgba8())
    }
}

#[derive(Hash, Eq, PartialEq, Clone)]
struct Key(PathBuf, Option<SystemTime>, u64);
struct Cache {
    jobs: mpsc::SyncSender<Key>,
    results: mpsc::Receiver<(Key, Option<image::RgbaImage>)>,
    pending: HashSet<Key>,
    slots: HashMap<Key, (i32, u64)>,
    clock: u64,
    limit: usize,
}
thread_local! {static CACHE:RefCell<Option<Cache>>=const{RefCell::new(Option::None)};}

pub fn reset(n: u32) {
    CACHE.with_borrow_mut(|c| *c = Option::None);
    if n == 0 {
        return;
    }
    let (tx, jobs) = mpsc::sync_channel::<Key>(96);
    let (results, rx) = mpsc::sync_channel(8);
    std::thread::spawn(move || {
        for key in jobs {
            let img = load(&key.0, n).map(|img| {
                let mut square = image::RgbaImage::new(n, n);
                image::imageops::overlay(
                    &mut square,
                    &img,
                    ((n - img.width()) / 2) as i64,
                    ((n - img.height()) / 2) as i64,
                );
                square
            });
            if results.send((key, img)).is_err() {
                break;
            }
        }
    });
    CACHE.with_borrow_mut(|c| {
        *c = Some(Cache {
            jobs: tx,
            results: rx,
            pending: HashSet::new(),
            slots: HashMap::new(),
            clock: 0,
            limit: (48 * 1024 * 1024 / (n as usize * n as usize * 4)).clamp(64, 1024),
        })
    })
}
pub fn request(row: &engine::Row) -> Option<i32> {
    if row.dir {
        return Option::None;
    }
    CACHE.with_borrow_mut(|cache| {
        let cache = cache.as_mut()?;
        if !matches!(
            row.kind.split_whitespace().next()?,
            "PDF" | "JPEG" | "JPG" | "PNG" | "WEBP" | "BMP" | "GIF" | "ICO"
        ) {
            return Option::None;
        }
        let key = Key(row.path.clone(), row.time, row.size);
        cache.clock += 1;
        if let Some((index, stamp)) = cache.slots.get_mut(&key) {
            *stamp = cache.clock;
            return (*index >= 0).then_some(*index);
        }
        if !cache.pending.contains(&key) && cache.jobs.try_send(key.clone()).is_ok() {
            cache.pending.insert(key);
        }
        Option::None
    })
}
pub unsafe fn poll() {
    if !CACHE.with_borrow(|c| c.is_some()) {
        return;
    }
    let l = list();
    let images = SendMessageW(l, LVM_GETIMAGELIST, LVSIL_NORMAL as usize, 0) as HIMAGELIST;
    let changed = CACHE.with_borrow_mut(|cache| {
        let Some(c) = cache.as_mut() else {
            return false;
        };
        let mut changed = false;
        for _ in 0..8 {
            let Ok((key, img)) = c.results.try_recv() else {
                break;
            };
            changed = true;
            c.pending.remove(&key);
            let index = if let Some(img) = img {
                let b = view::bitmap(img) as HBITMAP;
                let index = if ImageList_GetImageCount(images) as usize >= 6 + c.limit {
                    let oldest = c
                        .slots
                        .iter()
                        .filter(|(_, v)| v.0 >= 0)
                        .min_by_key(|(_, v)| v.1)
                        .map(|(k, _)| k.clone());
                    if let Some(old) = oldest {
                        let i = c.slots.remove(&old).unwrap().0;
                        if ImageList_Replace(images, i, b, null_mut()) != 0 {
                            i
                        } else {
                            -1
                        }
                    } else {
                        -1
                    }
                } else {
                    ImageList_Add(images, b, null_mut())
                };
                DeleteObject(b);
                index
            } else {
                -1
            };
            if index < 0 && c.slots.len() >= c.limit * 2 {
                if let Some(old) = c
                    .slots
                    .iter()
                    .filter(|(_, v)| v.0 < 0)
                    .min_by_key(|(_, v)| v.1)
                    .map(|(k, _)| k.clone())
                {
                    c.slots.remove(&old);
                }
            }
            c.clock += 1;
            c.slots.insert(key, (index, c.clock));
        }
        changed
    });
    if changed {
        InvalidateRect(l, null(), 0);
    }
}
