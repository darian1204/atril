//! Biblioteca en disco: documentos originales, imágenes de página y piezas.

use atril_core::Page;
use image::{DynamicImage, ImageDecoder, ImageError, ImageReader, imageops::FilterType};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub type Result<T> = std::result::Result<T, String>;

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Windows describe sus errores en su propio idioma; aquí se dicen en español.
fn disk(e: std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match e.kind() {
        NotFound => "No encontré el archivo".into(),
        PermissionDenied => "Windows no dio permiso para usar el archivo".into(),
        StorageFull => "Ya no hay espacio en el disco".into(),
        _ => format!("No se pudo usar el archivo (error {})", e.raw_os_error().unwrap_or(0)),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Doc {
    pub id: String,
    pub name: String,
    pub pages: usize,
    pub pdf: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Piece {
    pub id: String,
    pub title: String,
    pub doc: String,
    /// Páginas del documento, desde 0.
    pub pages: Vec<usize>,
    pub bpm: f64,
    pub instrument: String,
    pub part: usize,
    pub repeats: bool,
    pub created: u64,
    pub opened: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PageState {
    Pending,
    Reading,
    Ready,
    Empty,
    Error,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PieceCard {
    #[serde(flatten)]
    pub piece: Piece,
    pub cover: PathBuf,
    pub read: usize,
    /// Páginas leídas que no tienen pentagramas.
    pub empty: usize,
    pub failed: usize,
    pub suspicious: usize,
}

/// Sube cuando el lector mejora: las páginas sin corregir se leen otra vez.
const READER_VERSION: u32 = 2;

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub struct Library {
    pub root: PathBuf,
    pdfium: Option<PathBuf>,
}

/// Escribe completo o no escribe: un corte de luz no debe dañar la pieza.
fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, serde_json::to_vec(value).map_err(text)?).map_err(disk)?;
    fs::rename(&temporary, path).map_err(disk)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_slice(&fs::read(path).map_err(disk)?).map_err(text)
}

/// Los identificadores llegan de la interfaz: solo se aceptan los que crea la app.
fn safe(id: &str) -> Result<&str> {
    if !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()) { Ok(id) } else { Err("Identificador no válido".into()) }
}

const PAGE_WIDTH: u32 = 1900;
const THUMB_WIDTH: u32 = 720;

impl Library {
    pub fn new(root: PathBuf, pdfium: Option<PathBuf>) -> Result<Self> {
        for dir in ["docs", "pieces", "trash"] {
            fs::create_dir_all(root.join(dir)).map_err(disk)?;
        }
        Ok(Self { root, pdfium })
    }

    fn doc_dir(&self, id: &str) -> Result<PathBuf> {
        Ok(self.root.join("docs").join(safe(id)?))
    }

    pub fn piece_dir(&self, id: &str) -> Result<PathBuf> {
        Ok(self.root.join("pieces").join(safe(id)?))
    }

    pub fn doc(&self, id: &str) -> Result<Doc> {
        read_json(&self.doc_dir(id)?.join("doc.json"))
    }

    fn bind(&self) -> Result<pdfium_render::prelude::Pdfium> {
        use pdfium_render::prelude::*;
        let path = self.pdfium.as_ref().ok_or("Falta el lector de PDF")?;
        match Pdfium::bind_to_library(path) {
            Ok(bindings) => Ok(Pdfium::new(bindings)),
            Err(PdfiumError::PdfiumLibraryBindingsAlreadyInitialized) => Ok(Pdfium::default()),
            Err(e) => Err(format!("No se pudo abrir el lector de PDF: {e}")),
        }
    }

    pub fn import(&self, path: &Path) -> Result<Doc> {
        let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        let pdf = extension == "pdf";
        if !pdf && !matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp") {
            return Err("Solo se pueden agregar PDF o imágenes (PNG, JPG, WEBP, BMP)".into());
        }
        let id = format!("d{}", now());
        let dir = self.doc_dir(&id)?;
        fs::create_dir_all(dir.join("pages")).map_err(disk)?;
        let result = (|| {
            let source = dir.join(format!("source.{extension}"));
            fs::copy(path, &source).map_err(disk)?;
            let pages = if pdf {
                let pdfium = self.bind()?;
                let document = pdfium
                    .load_pdf_from_file(&source, None)
                    .map_err(|_| "El PDF está dañado o tiene contraseña".to_string())?;
                document.pages().len() as usize
            } else {
                1
            };
            if pages == 0 {
                return Err("El PDF no tiene páginas".into());
            }
            let name = path.file_stem().and_then(|n| n.to_str()).unwrap_or("Partitura").to_string();
            let doc = Doc { id: id.clone(), name, pages, pdf };
            write_json(&dir.join("doc.json"), &doc)?;
            if !pdf {
                // Una imagen dañada se rechaza aquí, antes de crear una pieza que no se podría abrir.
                self.page_image(&id, 0, false)?;
            }
            Ok(doc)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&dir);
        }
        result
    }

    /// Imagen de una página; la crea la primera vez.
    pub fn page_image(&self, doc: &str, page: usize, thumb: bool) -> Result<PathBuf> {
        let dir = self.doc_dir(doc)?;
        let out = dir.join("pages").join(if thumb { format!("m{page:04}.jpg") } else { format!("p{page:04}.png") });
        if out.exists() {
            return Ok(out);
        }
        let info = self.doc(doc)?;
        if page >= info.pages {
            return Err("La página no existe".into());
        }
        let width = if thumb { THUMB_WIDTH } else { PAGE_WIDTH };
        let image = if info.pdf {
            let pdfium = self.bind()?;
            let document = pdfium.load_pdf_from_file(&dir.join("source.pdf"), None).map_err(text)?;
            let page = document.pages().get(page as _).map_err(text)?;
            let config = pdfium_render::prelude::PdfRenderConfig::new().set_target_width(width as _);
            page.render_with_config(&config).map_err(text)?.as_image().map_err(text)?
        } else {
            let source = fs::read_dir(&dir)
                .map_err(disk)?
                .filter_map(|e| Some(e.ok()?.path()))
                .find(|p| p.file_stem().is_some_and(|s| s == "source"))
                .ok_or("Falta el archivo original")?;
            let reader = ImageReader::open(source).map_err(disk)?.with_guessed_format().map_err(disk)?;
            let decode = || {
                let mut decoder = reader.into_decoder()?;
                let orientation = decoder.orientation()?;
                let mut image = DynamicImage::from_decoder(decoder)?;
                image.apply_orientation(orientation);
                Ok(image)
            };
            let image = decode().map_err(|_: ImageError| "La imagen está dañada o no es una imagen")?;
            let limit = if thumb { THUMB_WIDTH } else { 2400 };
            if image.width() > limit { image.resize(limit, u32::MAX, FilterType::Triangle) } else { image }
        };
        let temporary = out.with_extension(if thumb { "tmp.jpg" } else { "tmp.png" });
        image.to_rgb8().save(&temporary).map_err(|e| match e {
            ImageError::IoError(e) => disk(e),
            e => text(e),
        })?;
        fs::rename(&temporary, &out).map_err(disk)?;
        Ok(out)
    }

    pub fn create_piece(&self, doc: &str, title: &str, pages: Vec<usize>) -> Result<Piece> {
        let info = self.doc(doc)?;
        if pages.is_empty() || pages.iter().any(|p| *p >= info.pages) {
            return Err("Elige al menos una página".into());
        }
        let time = now();
        let title = if title.trim().is_empty() { info.name } else { title.trim().to_string() };
        let piece = Piece {
            id: format!("p{time}"),
            title,
            doc: doc.to_string(),
            pages,
            bpm: 80.0,
            instrument: "violin".into(),
            part: 0,
            repeats: true,
            created: time,
            opened: time,
        };
        fs::create_dir_all(self.piece_dir(&piece.id)?).map_err(disk)?;
        self.save_piece(&piece)?;
        Ok(piece)
    }

    pub fn piece(&self, id: &str) -> Result<Piece> {
        read_json(&self.piece_dir(id)?.join("piece.json"))
    }

    pub fn save_piece(&self, piece: &Piece) -> Result<()> {
        write_json(&self.piece_dir(&piece.id)?.join("piece.json"), piece)
    }

    pub fn page_path(&self, piece: &str, index: usize) -> Result<PathBuf> {
        Ok(self.piece_dir(piece)?.join(format!("{index:04}.json")))
    }

    pub fn load_page(&self, piece: &str, index: usize) -> (PageState, Option<Page>) {
        let Ok(path) = self.page_path(piece, index) else { return (PageState::Error, None) };
        if let Ok(page) = read_json::<Page>(&path) {
            return if page.measures.is_empty() { (PageState::Empty, None) } else { (PageState::Ready, Some(page)) };
        }
        if path.with_extension("error").exists() { (PageState::Error, None) } else { (PageState::Pending, None) }
    }

    pub fn save_page(&self, piece: &str, index: usize, page: &Page) -> Result<()> {
        let path = self.page_path(piece, index)?;
        let _ = fs::remove_file(path.with_extension("error"));
        write_json(&path, page)
    }

    /// Guarda lo que leyó la app antes de cualquier corrección.
    pub fn save_original(&self, piece: &str, index: usize, page: &Page) -> Result<()> {
        let path = self.page_path(piece, index)?;
        fs::write(path.with_extension("version"), READER_VERSION.to_string()).map_err(disk)?;
        write_json(&path.with_extension("original.json"), page)
    }

    /// Aparta la lectura de una página para que se lea otra vez. Queda una copia de lo que había.
    pub fn set_aside(&self, piece: &str, index: usize) -> Result<()> {
        let path = self.page_path(piece, index)?;
        let _ = fs::remove_file(path.with_extension("error"));
        for (from, to) in [("json", "antes.json"), ("original.json", "antes.original.json")] {
            let from = path.with_extension(from);
            if from.exists() {
                fs::rename(from, path.with_extension(to)).map_err(disk)?;
            }
        }
        Ok(())
    }

    /// Aparta lo que leyó una versión anterior del lector, salvo las páginas con correcciones.
    pub fn refresh_old_readings(&self) -> Result<()> {
        for card in self.list()? {
            for index in 0..card.piece.pages.len() {
                let path = self.page_path(&card.piece.id, index)?;
                let version = fs::read_to_string(path.with_extension("version"));
                if version.ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1) >= READER_VERSION {
                    continue;
                }
                let read = |path: &Path| read_json::<serde_json::Value>(path).ok();
                let page = read(&path);
                if page.is_some() && page == read(&path.with_extension("original.json")) {
                    self.set_aside(&card.piece.id, index)?;
                }
            }
        }
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<PieceCard>> {
        let mut cards = Vec::new();
        for entry in fs::read_dir(self.root.join("pieces")).map_err(disk)?.flatten() {
            let Ok(piece) = read_json::<Piece>(&entry.path().join("piece.json")) else { continue };
            let Ok(cover) = self.page_image(&piece.doc, piece.pages[0], true) else { continue };
            let (mut read, mut empty, mut failed, mut suspicious) = (0, 0, 0, 0);
            for i in 0..piece.pages.len() {
                let (state, page) = self.load_page(&piece.id, i);
                read += matches!(state, PageState::Ready | PageState::Empty) as usize;
                empty += (state == PageState::Empty) as usize;
                failed += (state == PageState::Error) as usize;
                if let Some(page) = page {
                    suspicious += atril_core::check::suspicious(&page, piece.part, i == 0).iter().filter(|b| **b).count();
                }
            }
            cards.push(PieceCard { piece, cover, read, empty, failed, suspicious });
        }
        cards.sort_by_key(|c| std::cmp::Reverse(c.piece.opened));
        Ok(cards)
    }

    /// La pieza va a la papelera de Atril; no se borra del disco.
    pub fn discard(&self, id: &str) -> Result<()> {
        fs::rename(self.piece_dir(id)?, self.root.join("trash").join(safe(id)?)).map_err(disk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(dir: &Path) -> Library {
        let dll = Path::new(env!("CARGO_MANIFEST_DIR")).join("../vendor/pdfium/bin/pdfium.dll");
        Library::new(dir.join("library"), Some(dll)).unwrap()
    }

    #[test]
    fn image_becomes_a_piece() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Mi partitura.png");
        image::RgbImage::new(3000, 4000).save(&file).unwrap();
        let library = library(dir.path());
        let doc = library.import(&file).unwrap();
        assert_eq!((doc.name.as_str(), doc.pages), ("Mi partitura", 1));
        let page = library.page_image(&doc.id, 0, false).unwrap();
        assert_eq!(image::image_dimensions(page).unwrap(), (2400, 3200));
        let piece = library.create_piece(&doc.id, "", vec![0]).unwrap();
        assert_eq!(library.list().unwrap()[0].piece.title, "Mi partitura");
        assert_eq!(library.load_page(&piece.id, 0).0, PageState::Pending);
        library.save_page(&piece.id, 0, &Page::default()).unwrap();
        let card = &library.list().unwrap()[0];
        assert_eq!((card.read, card.empty), (1, 1));
        library.discard(&piece.id).unwrap();
        assert!(library.list().unwrap().is_empty());
        assert!(library.root.join("trash").join(&piece.id).join("piece.json").exists());
    }

    #[test]
    fn old_readings_are_refreshed_unless_corrected() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.png");
        image::RgbImage::new(300, 400).save(&file).unwrap();
        let library = library(dir.path());
        let doc = library.import(&file).unwrap();
        let state = |piece: &Piece| library.load_page(&piece.id, 0).0;
        let mut corrected = Page { measures: vec![Default::default()], ..Default::default() };
        let page = corrected.clone();
        corrected.measures[0].reviewed = true;
        let make = |page: &Page, old: bool| {
            let piece = library.create_piece(&doc.id, "", vec![0]).unwrap();
            library.save_original(&piece.id, 0, &self::Page { measures: vec![Default::default()], ..Default::default() }).unwrap();
            library.save_page(&piece.id, 0, page).unwrap();
            if old {
                fs::remove_file(library.page_path(&piece.id, 0).unwrap().with_extension("version")).unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(3));
            piece
        };
        let (old, edited, new) = (make(&page, true), make(&corrected, true), make(&page, false));
        library.refresh_old_readings().unwrap();
        assert_eq!((state(&old), state(&edited), state(&new)), (PageState::Pending, PageState::Ready, PageState::Ready));
        assert!(library.page_path(&old.id, 0).unwrap().with_extension("antes.json").exists());
    }

    #[test]
    fn rejects_bad_input() {
        let dir = tempfile::tempdir().unwrap();
        let library = library(dir.path());
        let bad = dir.path().join("malo.pdf");
        fs::write(&bad, b"no soy un pdf").unwrap();
        assert!(library.import(&bad).unwrap_err().contains("dañado"));
        assert!(library.import(&dir.path().join("x.exe")).is_err());
        assert_eq!(library.import(&dir.path().join("no-existe.pdf")).unwrap_err(), "No encontré el archivo");
        // Imágenes cortadas a la mitad o que no son imágenes.
        let good = dir.path().join("buena.png");
        image::RgbImage::from_fn(300, 400, |x, y| image::Rgb([(x * 7) as u8, (y * 5) as u8, (x * y) as u8])).save(&good).unwrap();
        let bytes = fs::read(&good).unwrap();
        for (name, content) in [("cortada.png", &bytes[..bytes.len() / 2]), ("texto.jpg", b"hola".as_slice()), ("vacia.png", b"")] {
            let bad = dir.path().join(name);
            fs::write(&bad, content).unwrap();
            assert!(library.import(&bad).unwrap_err().contains("dañada"), "{name}");
        }
        assert!(fs::read_dir(library.root.join("docs")).unwrap().next().is_none(), "queda basura");
        assert!(library.piece("../docs").is_err());
        assert!(library.discard("").is_err());
    }
}
