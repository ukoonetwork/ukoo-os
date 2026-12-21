//! Reading the files someone adds to the Library. The only place that opens them: what's read is cut by `ukoo-core`.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result, anyhow, bail, ensure};
use pdfium_render::prelude::*;
use ukoo_core::library::pdf::{self, Glyph, Place, Sheet};
use ukoo_core::library::{self, Block, Page};
use zip::ZipArchive;

// A Word file's text is a few hundred KB; this stops a file made to unpack without end.
const MOST_BYTES: u64 = 64 * 1024 * 1024;
const WORD_TEXT: &str = "word/document.xml";

// PDFium's build, the one pdfium-render's `pdfium_8125` is written against, and where its library sits in it.
const PDFIUM: &str = "pdfium/chromium-8125";
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const SYSTEM: &str = "mac-arm64/lib";
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const SYSTEM: &str = "linux-x64/lib";
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
const SYSTEM: &str = "linux-arm64/lib";
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
const SYSTEM: &str = "win-x64/bin";
#[cfg(all(target_os = "windows", target_arch = "aarch64"))]
const SYSTEM: &str = "win-arm64/bin";

/// A file's pages, by the kind its name says it is.
pub fn pages(path: &Path) -> Result<Vec<Page>> {
    let kind = path.extension().and_then(|kind| kind.to_str()).unwrap_or_default().to_lowercase();
    match kind.as_str() {
        "docx" => Ok(library::pages(&word(path)?)),
        "pdf" => Ok(library::pdf_pages(&pdf(path)?)),
        "doc" => bail!("that's Word's old format: save it as .docx or PDF"),
        _ => bail!("the Library takes PDF and Word (.docx) files"),
    }
}

fn word(path: &Path) -> Result<Vec<Block>> {
    let file = File::open(path).with_context(|| format!("couldn't open {}", path.display()))?;
    let mut archive = ZipArchive::new(file).with_context(|| format!("{} isn't a Word file", path.display()))?;
    let text = archive.by_name(WORD_TEXT).with_context(|| format!("{} isn't a Word file", path.display()))?;
    let mut xml = String::new();
    text.take(MOST_BYTES).read_to_string(&mut xml)?;
    library::word_blocks(&xml).map_err(|e| anyhow!("{} couldn't be read: {e}", path.display()))
}

/// PDFium, loaded once: it can't be loaded a second time in one run. A reader not there yet isn't remembered, so one
/// downloaded while Fren runs loads at the next PDF.
fn pdfium() -> Result<&'static Pdfium> {
    static LOADED: OnceLock<Result<Pdfium, String>> = OnceLock::new();
    let library: PathBuf = Pdfium::pdfium_platform_library_name_at_path(&crate::models_folder().join(format!("{PDFIUM}-{SYSTEM}")));
    if LOADED.get().is_none() && !library.is_file() {
        bail!("the Library's PDF reader isn't set up yet: `ukoo setup --with library` gets it");
    }
    let loaded = LOADED.get_or_init(|| {
        Pdfium::bind_to_library(&library).map(Pdfium::new).map_err(|e| format!("PDFium didn't load from {}: {e}", library.display()))
    });
    loaded.as_ref().map_err(|e| anyhow!("{e}"))
}

/// A PDF opened, unless it's locked with a password or forbids copying its words.
/// The title a PDF keeps for itself, when it has one fit to show.
pub fn pdf_title(path: &Path) -> Option<String> {
    let document = open(path).ok()?;
    let title = document.metadata().get(PdfDocumentMetadataTagType::Title)?;
    library::stored_title(title.value())
}

fn open(path: &Path) -> Result<PdfDocument<'static>> {
    let document = match pdfium()?.load_pdf_from_file(path, None) {
        Err(PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError)) => {
            bail!("{} is locked with a password, and the Library doesn't open protected files", path.display())
        }
        opened => opened.map_err(|e| anyhow!("{} couldn't be opened as a PDF: {e}", path.display()))?,
    };
    let may_copy = document.permissions().can_extract_text_and_graphics().unwrap_or(true);
    ensure!(may_copy, "{} forbids copying its words, and the Library doesn't open protected files", path.display());
    Ok(document)
}

/// What's on each page of a PDF: its runs of text and pictures with their places, measured from the page's top left.
fn pdf(path: &Path) -> Result<Vec<Sheet>> {
    open(path)?.pages().iter().map(|page| sheet(&page)).collect()
}

/// A picture of a page: red, green, blue and alpha for each pixel, row by row from the top left.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Page `number`, counted from 0, of the PDF at `path`, drawn `width` pixels wide on white.
pub fn picture(path: &Path, number: usize, width: u32) -> Result<Picture> {
    let document = open(path)?;
    let page = document.pages().get(number as PdfPageIndex).map_err(|e| anyhow!("no page {} in {}: {e}", number + 1, path.display()))?;
    let drawn = PdfRenderConfig::new().set_target_width(width as Pixels).render_form_data(true);
    let bitmap = page.render_with_config(&drawn).map_err(|e| anyhow!("page {} couldn't be drawn: {e}", number + 1))?;
    Ok(Picture { width: bitmap.width() as u32, height: bitmap.height() as u32, rgba: bitmap.as_rgba_bytes() })
}

/// A picture as a PNG file's bytes.
pub fn png(picture: &Picture) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, picture.width, picture.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&picture.rgba)?;
    writer.finish()?;
    Ok(bytes)
}

fn sheet(page: &PdfPage) -> Result<Sheet> {
    let height = page.height().value;
    let text = page.text().map_err(|e| anyhow!("a page's words couldn't be read: {e}"))?;
    let glyphs: Vec<Glyph> = text
        .chars()
        .iter()
        .map(|letter| Glyph {
            letter: letter.unicode_char().unwrap_or(' '),
            place: letter.loose_bounds().ok().map(|bounds| place(&bounds, height)),
            size: letter.scaled_font_size().value,
        })
        .collect();
    let pictures = page
        .objects()
        .iter()
        .filter(|object| object.object_type() == PdfPageObjectType::Image)
        .filter_map(|object| object.bounds().ok())
        .map(|bounds| place(&bounds.to_rect(), height))
        .collect();
    Ok(Sheet { width: page.width().value, height, lines: pdf::lines(&glyphs), pictures })
}

/// PDFium measures up from the page's foot.
fn place(bounds: &PdfRect, height: f32) -> Place {
    Place {
        left: bounds.left().value,
        right: bounds.right().value,
        top: height - bounds.top().value,
        bottom: height - bounds.bottom().value,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use super::*;

    fn kept(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let path = std::env::temp_dir().join(format!("ukoo-library-{}-{name}", std::process::id()));
        let mut archive = ZipWriter::new(File::create(&path).unwrap());
        for (inside, text) in files {
            archive.start_file(*inside, SimpleFileOptions::default()).unwrap();
            archive.write_all(text.as_bytes()).unwrap();
        }
        archive.finish().unwrap();
        path
    }

    #[test]
    fn a_word_file_is_read_into_pages() {
        let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Elasticity</w:t></w:r></w:p>
            <w:p><w:r><w:t>When the price rises, people buy less.</w:t></w:r></w:p></w:body></w:document>"#;
        let path = kept("notes.docx", &[(WORD_TEXT, xml)]);
        let pages = pages(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].heading.as_deref(), Some("Elasticity"));
        assert_eq!(pages[0].blocks[1], Block::text("When the price rises, people buy less."));
    }

    #[test]
    fn what_isnt_a_word_file_is_refused() {
        let path = kept("other.docx", &[("mimetype", "application/epub+zip")]);
        let refused = pages(&path).unwrap_err().to_string();
        std::fs::remove_file(&path).unwrap();
        assert!(refused.contains("isn't a Word file"), "{refused}");
        assert!(pages(Path::new("sheet.xlsx")).unwrap_err().to_string().contains("PDF and Word"));
        assert!(pages(Path::new("old.doc")).unwrap_err().to_string().contains("old format"));
    }
}
