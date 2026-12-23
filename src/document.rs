use super::*;
use calamine::{Data, Reader};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};
pub enum Body {
    Picture(image::RgbaImage),
    Grid(Vec<Vec<String>>, u32, u32),
    Text(Vec<String>),
}
pub struct Document {
    pub body: Body,
    pub title: String,
    pub pages: u32,
}
impl Document {
    fn text(title: &str, content: String) -> Self {
        let lines = content
            .lines()
            .flat_map(|s| {
                let mut out = vec![];
                let mut line = String::new();
                for ch in s.chars() {
                    if line.len() >= 4000 {
                        out.push(std::mem::take(&mut line))
                    }
                    line.push(ch)
                }
                out.push(line.replace('\t', "    "));
                out
            })
            .take(200000)
            .collect();
        Self {
            title: title.into(),
            pages: 1,
            body: Body::Text(lines),
        }
    }
}
fn sheet(path: &Path, index: u32) -> Option<Document> {
    let mut book = calamine::open_workbook_auto(path).ok()?;
    let names = book.sheet_names();
    let name = names.get(index as usize)?;
    let range = book.worksheet_range(name).ok()?;
    let (r, c) = range.start().unwrap_or_default();
    let (height, width) = range.get_size();
    let limit = 1_000_000 / width.max(1);
    let mut title = format!("{}   ·   {} rows × {} columns", name, height, width);
    if height > limit {
        title += &format!("   ·   First {limit} rows")
    }
    let rows = range
        .rows()
        .take(limit)
        .map(|row| {
            row.iter()
                .map(|cell| match cell {
                    Data::DateTime(v) => v
                        .as_datetime()
                        .map(|dt| dt.to_string())
                        .unwrap_or_else(|| cell.to_string()),
                    _ => cell.to_string(),
                })
                .collect()
        })
        .collect();
    Some(Document {
        body: Body::Grid(rows, r, c),
        pages: names.len() as u32,
        title,
    })
}
fn archive(path: &Path, ext: &str, index: u32) -> Option<Document> {
    let mut zip = zip::ZipArchive::new(File::open(path).ok()?).ok()?;
    let mut slides = zip
        .file_names()
        .flatten()
        .filter_map(|s| {
            s.strip_prefix("ppt/slides/slide")?
                .strip_suffix(".xml")?
                .parse::<usize>()
                .ok()
        })
        .collect::<Vec<_>>();
    slides.sort_unstable();
    let part = match ext {
        "docx" | "docm" => "word/document.xml".into(),
        "pptx" | "pptm" => format!("ppt/slides/slide{}.xml", slides.get(index as usize)?),
        "odt" | "odp" => "content.xml".into(),
        _ => {
            return Some(Document::text(
                "Archive contents",
                zip.file_names()
                    .flatten()
                    .take(50000)
                    .collect::<Vec<_>>()
                    .join("\n"),
            ));
        }
    };
    let mut xml = String::new();
    zip.by_name(&part)
        .ok()?
        .take(16 * 1024 * 1024)
        .read_to_string(&mut xml)
        .ok()?;
    let mut reader = quick_xml::Reader::from_str(&xml);
    use quick_xml::events::Event;
    let mut text = String::new();
    loop {
        match reader.read_event().ok()? {
            Event::Text(t) => text.push_str(&t.xml10_content()),
            Event::GeneralRef(r) => {
                let raw = format!("&{};", r.xml10_content());
                text.push_str(&quick_xml::escape::unescape(&raw).ok()?);
            }
            Event::End(e) if e.local_name().as_ref() == "p" => text.push('\n'),
            Event::Empty(e) if e.local_name().as_ref() == "br" => text.push('\n'),
            Event::Eof => break,
            _ => {}
        }
    }
    let mut doc = Document::text("Document text", text);
    doc.pages = slides.len().max(1) as u32;
    Some(doc)
}
fn raw(path: &Path, index: u32) -> std::io::Result<Document> {
    let mut f = File::open(path)?;
    let size = f.metadata()?.len();
    const BLOCK: u64 = 65536;
    f.seek(SeekFrom::Start(index as u64 * BLOCK))?;
    let mut data = vec![];
    f.take(BLOCK).read_to_end(&mut data)?;
    let mut doc = if data.starts_with(&[255, 254]) || data.starts_with(&[254, 255]) {
        let little = data[0] == 255;
        let words = data[2..]
            .chunks_exact(2)
            .map(|w| {
                if little {
                    u16::from_le_bytes([w[0], w[1]])
                } else {
                    u16::from_be_bytes([w[0], w[1]])
                }
            })
            .collect::<Vec<_>>();
        Document::text("UTF-16 text", String::from_utf16_lossy(&words))
    } else if !data.contains(&0)
        && std::str::from_utf8(&data)
            .is_ok_and(|s| !s.chars().any(|c| c.is_control() && !c.is_whitespace()))
    {
        Document::text("Text", String::from_utf8_lossy(&data).into_owned())
    } else {
        use std::fmt::Write;
        let mut text = String::new();
        for (i, row) in data.chunks(16).enumerate() {
            let _ = write!(text, "{:08X}    ", index as u64 * BLOCK + i as u64 * 16);
            for byte in row {
                let _ = write!(text, "{byte:02X} ");
            }
            text.push_str("    ");
            for b in row {
                text.push(if b.is_ascii_graphic() {
                    *b as char
                } else {
                    '.'
                })
            }
            text.push('\n');
        }
        Document::text("Binary data · Hex view", text)
    };
    doc.pages = size.div_ceil(BLOCK).clamp(1, u32::MAX as u64) as u32;
    Ok(doc)
}
pub fn load(path: &Path, index: u32) -> Document {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let size = path.metadata().map_or(0, |m| m.len());
    let doc = match ext.as_str() {
        "pdf" => thumbnails::pdf(path, index, 2400).map(|(img, pages)| Document {
            title: "PDF".into(),
            body: Body::Picture(img),
            pages,
        }),
        "xls" | "xlsx" | "xlsm" | "xlsb" | "ods" if size <= 64 * 1024 * 1024 => sheet(path, index),
        "csv" | "tsv" if size <= 16 * 1024 * 1024 => csv::ReaderBuilder::new()
            .delimiter(if ext == "csv" { b',' } else { b'\t' })
            .flexible(true)
            .has_headers(false)
            .from_path(path)
            .ok()
            .and_then(|mut reader| {
                let mut rows = vec![];
                let mut cells = 0;
                let mut title = "Delimited text".to_owned();
                for row in reader.records() {
                    let row = row.ok()?;
                    cells += row.len();
                    if cells > 1_000_000 {
                        title += " · First million cells";
                        break;
                    }
                    rows.push(row.iter().map(String::from).collect());
                }
                Some(Document {
                    title,
                    pages: 1,
                    body: Body::Grid(rows, 0, 0),
                })
            }),
        "zip" | "jar" | "docx" | "docm" | "pptx" | "pptm" | "odt" | "odp" => {
            archive(path, &ext, index)
        }
        _ => thumbnails::load(path, 4096).map(|img| Document {
            title: format!("Image   ·   {} × {}", img.width(), img.height()),
            body: Body::Picture(img),
            pages: 1,
        }),
    };
    doc.unwrap_or_else(|| {
        raw(path, index).unwrap_or_else(|e| Document::text("File unavailable", e.to_string()))
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn viewer_formats() {
        let path = std::env::temp_dir().join(format!("rust-view-{}.csv", std::process::id()));
        std::fs::write(&path, "Name,Price\n\"Tea, hot\",15").unwrap();
        let Body::Grid(rows, 0, 0) = load(&path, 0).body else {
            panic!()
        };
        assert_eq!(rows[1], ["Tea, hot", "15"]);
        std::fs::write(&path, vec![0; 65537]).unwrap();
        let doc = raw(&path, 1).unwrap();
        assert_eq!(doc.pages, 2);
        assert!(matches!(doc.body,Body::Text(lines) if lines[0].starts_with("00010000")));
        std::fs::remove_file(path).unwrap();
        assert!(matches!(
            load(Path::new("assets/folder.png"), 0).body,
            Body::Picture(_)
        ));
        assert_eq!(load(Path::new("Cargo.toml"), 0).title, "Text");
    }
}
