//! XPS -> JPG conversion.
//!
//! An XPS file is a ZIP package. Pages (`*.fpage`) are XAML-like XML that refer to
//! embedded raster images through `ImageSource="/Resources/..."` on `ImageBrush` elements.
//! For screen printouts the page is essentially one full-resolution screenshot, so we
//! extract every referenced image at its native resolution and save it as JPEG.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Read};
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, RgbImage};

pub struct Options {
    /// JPEG quality 1..=100.
    pub quality: u8,
    /// Write next to the source file when `None`.
    pub out_dir: Option<PathBuf>,
}

/// Converts one XPS file. Returns the paths of the JPG files written.
pub fn convert_file(xps: &Path, opts: &Options) -> Result<Vec<PathBuf>, String> {
    let file = File::open(xps).map_err(|e| format!("cannot open: {e}"))?;
    let mut pkg = Package::open(file)?;

    let pages = pkg.page_parts()?;
    if pages.is_empty() {
        return Err("no pages found in XPS document".into());
    }

    // (page number, image part name) in document order, duplicates on a page removed.
    let mut images: Vec<(usize, String)> = Vec::new();
    for (idx, page) in pages.iter().enumerate() {
        let xml = pkg.read_text(page)?;
        let doc = parse_xml(&xml).map_err(|e| format!("{page}: {e}"))?;
        let mut seen = Vec::new();
        for node in doc.descendants().filter(|n| n.is_element()) {
            if let Some(src) = node.attribute("ImageSource") {
                // Markup extensions such as {ColorConvertedBitmap a b} carry the image as first argument.
                let src = src
                    .trim()
                    .strip_prefix("{ColorConvertedBitmap")
                    .map(|s| s.trim().split_whitespace().next().unwrap_or(""))
                    .unwrap_or(src.trim());
                let part = resolve(page, src);
                if !seen.contains(&part) {
                    seen.push(part.clone());
                    images.push((idx + 1, part));
                }
            }
        }
    }
    if images.is_empty() {
        return Err("no images found in XPS document".into());
    }

    let stem = xps
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "output".into());
    let dir = match &opts.out_dir {
        Some(d) => d.clone(),
        None => xps.parent().map(Path::to_path_buf).unwrap_or_default(),
    };
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create output folder: {e}"))?;

    let multi_page = pages.len() > 1;
    let total = images.len();
    let mut written = Vec::new();
    for (n, (page_no, part)) in images.iter().enumerate() {
        let bytes = pkg.read_bytes(part)?;
        let img = image::load_from_memory(&bytes)
            .map_err(|e| format!("cannot decode image {part}: {e}"))?;
        let rgb = flatten_to_rgb(img);

        let name = if total == 1 {
            format!("{stem}.jpg")
        } else if multi_page {
            let on_page = images[..=n].iter().filter(|(p, _)| p == page_no).count();
            format!("{stem}_p{page_no}_{on_page}.jpg")
        } else {
            format!("{stem}_{}.jpg", n + 1)
        };
        let out = dir.join(name);
        let f = File::create(&out).map_err(|e| format!("cannot write {}: {e}", out.display()))?;
        let mut enc = JpegEncoder::new_with_quality(BufWriter::new(f), opts.quality.clamp(1, 100));
        enc.encode_image(&rgb)
            .map_err(|e| format!("JPEG encoding failed: {e}"))?;
        written.push(out);
    }
    Ok(written)
}

/// JPEG has no alpha: composite transparent pixels over white.
fn flatten_to_rgb(img: DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.into_rgb8();
    }
    let rgba = img.into_rgba8();
    let (w, h) = rgba.dimensions();
    let mut out = RgbImage::new(w, h);
    for (dst, src) in out.pixels_mut().zip(rgba.pixels()) {
        let a = src[3] as u32;
        for c in 0..3 {
            dst[c] = ((src[c] as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        }
    }
    out
}

fn parse_xml(text: &str) -> Result<roxmltree::Document<'_>, String> {
    let opts = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    roxmltree::Document::parse_with_options(text, opts).map_err(|e| e.to_string())
}

/// Resolves a (possibly relative) part URI against the part that references it.
/// Returns a normalized part name without leading slash.
fn resolve(base_part: &str, target: &str) -> String {
    let target = percent_decode(target.trim());
    let mut segs: Vec<String> = if target.starts_with('/') {
        Vec::new()
    } else {
        let mut s: Vec<String> = base_part.split('/').map(str::to_owned).collect();
        s.pop(); // drop file name of the base part
        s
    };
    for seg in target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                segs.pop();
            }
            s => segs.push(s.to_owned()),
        }
    }
    segs.retain(|s| !s.is_empty());
    segs.join("/")
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn natural_key(s: &str) -> Vec<(String, u64)> {
    // Split into (text, number) chunks so "2.fpage" sorts before "10.fpage".
    let mut out = Vec::new();
    let mut text = String::new();
    let mut num = String::new();
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            num.push(ch);
        } else {
            if !num.is_empty() {
                out.push((std::mem::take(&mut text), num.parse().unwrap_or(0)));
                num.clear();
            }
            text.push(ch.to_ascii_lowercase());
        }
    }
    out.push((text, num.parse().unwrap_or(0)));
    out
}

struct Package {
    zip: zip::ZipArchive<File>,
    /// lowercase part name -> actual entry name in the zip
    names: HashMap<String, String>,
}

impl Package {
    fn open(file: File) -> Result<Self, String> {
        let zip = zip::ZipArchive::new(file).map_err(|_| "not a valid XPS (zip) file".to_string())?;
        let mut names = HashMap::new();
        for name in zip.file_names().flatten() {
            let key = name.trim_start_matches('/').to_lowercase();
            names.insert(key, name.into_owned());
        }
        Ok(Self { zip, names })
    }

    fn has(&self, part: &str) -> bool {
        self.names.contains_key(&part.to_lowercase())
    }

    /// Reads a part. Handles interleaved parts stored as `name/[0].piece`, `name/[1].piece`, ...
    fn read_bytes(&mut self, part: &str) -> Result<Vec<u8>, String> {
        let key = part.to_lowercase();
        if let Some(real) = self.names.get(&key).cloned() {
            return self.read_entry(&real);
        }
        let prefix = format!("{key}/[");
        let mut pieces: Vec<(String, String)> = self
            .names
            .iter()
            .filter(|(k, _)| k.starts_with(&prefix) && k.ends_with(".piece"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if pieces.is_empty() {
            return Err(format!("missing part in package: /{part}"));
        }
        pieces.sort_by_key(|(k, _)| natural_key(k));
        let mut data = Vec::new();
        for (_, real) in pieces {
            data.extend(self.read_entry(&real)?);
        }
        Ok(data)
    }

    fn read_entry(&mut self, real: &str) -> Result<Vec<u8>, String> {
        let mut entry = self.zip.by_name(real).map_err(|e| format!("{real}: {e}"))?;
        let mut data = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut data).map_err(|e| format!("{real}: {e}"))?;
        Ok(data)
    }

    fn read_text(&mut self, part: &str) -> Result<String, String> {
        let bytes = self.read_bytes(part)?;
        // XPS markup may be UTF-8 (with BOM) or UTF-16.
        let text = if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
            let le = bytes[0] == 0xFF;
            let units: Vec<u16> = bytes[2..]
                .chunks_exact(2)
                .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
                .collect();
            String::from_utf16_lossy(&units)
        } else {
            String::from_utf8_lossy(&bytes).into_owned()
        };
        Ok(text.trim_start_matches('\u{feff}').to_owned())
    }

    /// Page part names in reading order: _rels/.rels -> FixedDocumentSequence -> FixedDocument -> pages.
    /// Falls back to all *.fpage parts sorted naturally if the structure can't be followed.
    fn page_parts(&mut self) -> Result<Vec<String>, String> {
        if let Some(pages) = self.page_parts_structured() {
            if !pages.is_empty() {
                return Ok(pages);
            }
        }
        let mut pages: Vec<String> = self
            .names
            .keys()
            .filter(|k| k.ends_with(".fpage"))
            .map(|k| self.names[k].trim_start_matches('/').to_owned())
            .collect();
        pages.sort_by_key(|p| natural_key(p));
        Ok(pages)
    }

    fn page_parts_structured(&mut self) -> Option<Vec<String>> {
        let rels = self.read_text("_rels/.rels").ok()?;
        let root = {
            let doc = parse_xml(&rels).ok()?;
            doc.descendants()
                .filter(|n| n.has_tag_name("Relationship"))
                .find(|n| n.attribute("Type").is_some_and(|t| t.ends_with("/fixedrepresentation")))
                .and_then(|n| n.attribute("Target"))
                .map(|t| resolve("", t))?
        };

        let seq_xml = self.read_text(&root).ok()?;
        let docs: Vec<String> = {
            let doc = parse_xml(&seq_xml).ok()?;
            let root_el = doc.root_element();
            if root_el.tag_name().name() == "FixedDocument" {
                vec![root.clone()]
            } else {
                doc.descendants()
                    .filter(|n| n.has_tag_name("DocumentReference"))
                    .filter_map(|n| n.attribute("Source"))
                    .map(|s| resolve(&root, s))
                    .collect()
            }
        };

        let mut pages = Vec::new();
        for d in docs {
            let xml = self.read_text(&d).ok()?;
            let doc = parse_xml(&xml).ok()?;
            for n in doc.descendants().filter(|n| n.has_tag_name("PageContent")) {
                if let Some(src) = n.attribute("Source") {
                    let p = resolve(&d, src);
                    if self.has(&p) {
                        pages.push(p);
                    }
                }
            }
        }
        Some(pages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_paths() {
        assert_eq!(resolve("Documents/1/Pages/1.fpage", "/Resources/a.png"), "Resources/a.png");
        assert_eq!(resolve("Documents/1/Pages/1.fpage", "../../../Resources/a.png"), "Resources/a.png");
        assert_eq!(resolve("FixedDocumentSequence.fdseq", "Documents/1/FixedDocument.fdoc"), "Documents/1/FixedDocument.fdoc");
        assert_eq!(resolve("", "/a%20b.png"), "a b.png");
    }

    /// Converts everything in ./testfiles (if present) and checks the JPGs decode at full size.
    #[test]
    fn converts_testfiles() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir = ["2.testfiles", "testfiles"].iter().map(|d| root.join(d)).find(|d| d.is_dir()).unwrap_or_default();
        let Ok(entries) = std::fs::read_dir(&dir) else { return };
        let out = std::env::temp_dir().join("xps2jpg_test_out");
        let _ = std::fs::remove_dir_all(&out);
        let opts = Options { quality: 95, out_dir: Some(out.clone()) };
        let mut n = 0;
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("xps")) {
                let written = convert_file(&p, &opts).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
                assert_eq!(written.len(), 1);
                let img = image::open(&written[0]).unwrap();
                assert_eq!((img.width(), img.height()), (1920, 1200));
                n += 1;
            }
        }
        assert!(n > 0);
        println!("converted {n} files into {}", out.display());
    }
}
