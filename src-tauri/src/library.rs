//! Biblioteca en disco: documentos originales, imágenes de página y piezas.

use atril_core::Page;
use image::{DynamicImage, ImageDecoder, ImageError, ImageReader, imageops::FilterType};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub type Result<T> = std::result::Result<T, String>;

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// El sistema describe sus errores en su propio idioma; aquí se dicen en español.
fn disk(e: std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match e.kind() {
        NotFound => "No encontré el archivo".into(),
        PermissionDenied => "No hay permiso para usar el archivo".into(),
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
    let data = serde_json::to_vec(value).map_err(text)?;
    let write = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(&data)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write {
        let _ = fs::remove_file(&temporary);
        return Err(disk(e));
    }
    fs::rename(&temporary, path).map_err(disk)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_slice(&fs::read(path).map_err(disk)?).map_err(text)
}

/// Lee `piece.json`; si falta o está dañado intenta con su copia de respaldo.
fn read_piece_dir(dir: &Path) -> Result<Piece> {
    let path = dir.join("piece.json");
    read_json::<Piece>(&path).or_else(|e| read_json::<Piece>(&path.with_extension("copia.json")).map_err(|_| e))
}

/// Extrae la marca de tiempo (ms) de un id `d<ms>`; rechaza cualquier otro nombre.
fn doc_timestamp(name: &str) -> Option<u64> {
    let rest = name.strip_prefix('d')?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

fn read_chunk(file: &mut fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        match file.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(total)
}

fn files_equal(a: &Path, b: &Path) -> bool {
    let (Ok(mut fa), Ok(mut fb)) = (fs::File::open(a), fs::File::open(b)) else { return false };
    let (mut ba, mut bb) = ([0u8; 65536], [0u8; 65536]);
    loop {
        let (Ok(na), Ok(nb)) = (read_chunk(&mut fa, &mut ba), read_chunk(&mut fb, &mut bb)) else {
            return false;
        };
        if na != nb || ba[..na] != bb[..nb] {
            return false;
        }
        if na == 0 {
            return true;
        }
    }
}

/// Los identificadores llegan de la interfaz: solo se aceptan los que crea la app.
fn safe(id: &str) -> Result<&str> {
    if !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()) { Ok(id) } else { Err("Identificador no válido".into()) }
}

const PAGE_WIDTH: u32 = 1900;
const THUMB_WIDTH: u32 = 720;
const ORPHAN_MAX_AGE_MS: u64 = 24 * 60 * 60 * 1000;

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

    fn find_duplicate_doc(&self, path: &Path, extension: &str, size: u64) -> Option<Doc> {
        let source_name = format!("source.{extension}");
        for entry in fs::read_dir(self.root.join("docs")).ok()?.flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            if entry.file_name().to_str().and_then(doc_timestamp).is_none() {
                continue;
            }
            let dir = entry.path();
            let candidate = dir.join(&source_name);
            if fs::symlink_metadata(&candidate).is_ok_and(|m| m.file_type().is_file() && m.len() == size)
                && files_equal(path, &candidate)
            {
                if let Ok(doc) = read_json::<Doc>(&dir.join("doc.json")) {
                    return Some(doc);
                }
            }
        }
        None
    }

    pub fn import(&self, path: &Path) -> Result<Doc> {
        let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        let pdf = extension == "pdf";
        if !pdf && !matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp") {
            return Err("Solo se pueden agregar PDF o imágenes (PNG, JPG, WEBP, BMP)".into());
        }
        let size = fs::metadata(path).map_err(disk)?.len();
        if let Some(existing) = self.find_duplicate_doc(path, &extension, size) {
            return Ok(existing);
        }
        let mut ms = now();
        while self.root.join("docs").join(format!("d{ms}")).exists() {
            ms += 1;
        }
        let id = format!("d{ms}");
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
        fs::create_dir_all(dir.join("pages")).map_err(disk)?;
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
        let mut time = now();
        while self.root.join("pieces").join(format!("p{time}")).exists()
            || self.root.join("trash").join(format!("p{time}")).exists()
        {
            time += 1;
        }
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
        read_piece_dir(&self.piece_dir(id)?)
    }

    pub fn save_piece(&self, piece: &Piece) -> Result<()> {
        let path = self.piece_dir(&piece.id)?.join("piece.json");
        write_json(&path, piece)?;
        write_json(&path.with_extension("copia.json"), piece)
    }

    pub fn page_path(&self, piece: &str, index: usize) -> Result<PathBuf> {
        Ok(self.piece_dir(piece)?.join(format!("{index:04}.json")))
    }

    pub fn load_page(&self, piece: &str, index: usize) -> (PageState, Option<Page>) {
        let Ok(path) = self.page_path(piece, index) else { return (PageState::Error, None) };
        if !path.exists() {
            return if path.with_extension("error").exists() {
                (PageState::Error, None)
            } else {
                (PageState::Pending, None)
            };
        }
        let page = read_json::<Page>(&path).or_else(|_| read_json::<Page>(&path.with_extension("copia.json")));
        match page {
            Ok(page) if page.measures.is_empty() => (PageState::Empty, None),
            Ok(page) => (PageState::Ready, Some(page)),
            Err(_) => (PageState::Error, None),
        }
    }

    pub fn save_page(&self, piece: &str, index: usize, page: &Page) -> Result<()> {
        let path = self.page_path(piece, index)?;
        let _ = fs::remove_file(path.with_extension("error"));
        write_json(&path, page)?;
        write_json(&path.with_extension("copia.json"), page)
    }

    /// Prepara una página con error para volver a leerla; si su JSON está dañado lo aparta sin pisar previos.
    pub fn retry_page(&self, piece: &str, index: usize) -> Result<()> {
        let path = self.page_path(piece, index)?;
        let _ = fs::remove_file(path.with_extension("error"));
        let damaged = path.exists()
            && read_json::<Page>(&path).is_err()
            && read_json::<Page>(&path.with_extension("copia.json")).is_err();
        if damaged {
            let mut target = path.with_extension("danado.json");
            let mut n = 2u32;
            while target.exists() {
                target = path.with_extension(format!("danado-{n}.json"));
                n += 1;
            }
            fs::rename(&path, &target).map_err(disk)?;
        }
        Ok(())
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
        let _ = fs::remove_file(path.with_extension("copia.json"));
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
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let Ok(piece) = read_piece_dir(&entry.path()) else { continue };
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

    /// Documentos usados por `pieces/` y por `trash/`. Falla si alguna pieza no se puede leer.
    fn referenced_docs(&self) -> Result<(HashSet<String>, HashSet<String>)> {
        let scan = |folder: PathBuf| -> Result<HashSet<String>> {
            let mut docs = HashSet::new();
            for entry in fs::read_dir(&folder).map_err(disk)? {
                let entry = entry.map_err(disk)?;
                if !entry.file_type().map_err(disk)?.is_dir() {
                    continue;
                }
                docs.insert(read_piece_dir(&entry.path())?.doc);
            }
            Ok(docs)
        };
        Ok((scan(self.root.join("pieces"))?, scan(self.root.join("trash"))?))
    }

    /// Borra un documento solo si ninguna pieza (activa o en papelera) lo usa.
    pub fn discard_doc(&self, id: &str) -> Result<()> {
        if doc_timestamp(id).is_none() {
            return Err("Identificador no válido".into());
        }
        let (active, trashed) = self.referenced_docs()?;
        if active.contains(id) || trashed.contains(id) {
            return Ok(());
        }
        let dir = self.root.join("docs").join(id);
        if fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_dir()) {
            fs::remove_dir_all(&dir).map_err(disk)?;
        }
        Ok(())
    }

    /// Limpia huérfanos con más de 24 h y elimina `pages/` de documentos que solo están en la papelera.
    pub fn clean_docs(&self) -> Result<()> {
        let (active, trashed) = self.referenced_docs()?;
        let current = now();
        for entry in fs::read_dir(self.root.join("docs")).map_err(disk)? {
            let entry = entry.map_err(disk)?;
            if !entry.file_type().map_err(disk)?.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let Some(id) = name.to_str() else { continue };
            let Some(created) = doc_timestamp(id) else { continue };
            if active.contains(id) {
                continue;
            }
            let path = entry.path();
            if trashed.contains(id) {
                let pages = path.join("pages");
                if fs::symlink_metadata(&pages).is_ok_and(|m| m.file_type().is_dir()) {
                    let _ = fs::remove_dir_all(&pages);
                }
            } else if current.saturating_sub(created) > ORPHAN_MAX_AGE_MS {
                let _ = fs::remove_dir_all(&path);
            }
        }
        Ok(())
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

    fn save_png(path: &Path, seed: u8) {
        image::RgbImage::from_fn(32, 32, |x, y| image::Rgb([(x as u8).wrapping_add(seed), y as u8, seed]))
            .save(path)
            .unwrap();
    }

    #[test]
    fn damaged_page_uses_backup_or_errors_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.png");
        save_png(&file, 1);
        let library = library(dir.path());
        let doc = library.import(&file).unwrap();
        let piece = library.create_piece(&doc.id, "Sonata", vec![0]).unwrap();
        let mut page = Page { measures: vec![Default::default()], ..Default::default() };
        page.measures[0].reviewed = true;
        library.save_page(&piece.id, 0, &page).unwrap();

        let path = library.page_path(&piece.id, 0).unwrap();
        let backup = path.with_extension("copia.json");
        assert!(backup.exists());

        // Principal dañado + copia buena -> recupera las correcciones desde la copia.
        fs::write(&path, b"{roto").unwrap();
        let (state, loaded) = library.load_page(&piece.id, 0);
        assert_eq!(state, PageState::Ready);
        assert!(loaded.unwrap().measures[0].reviewed);

        // Sin copia (o copia también dañada) -> Error, nunca Pending, sin tocar el archivo dañado.
        fs::remove_file(&backup).unwrap();
        assert_eq!(library.load_page(&piece.id, 0), (PageState::Error, None));
        assert_eq!(fs::read(&path).unwrap(), b"{roto");

        // retry_page aparta a danado.json y deja Pending; un segundo daño no pisa el primero.
        library.retry_page(&piece.id, 0).unwrap();
        assert_eq!(library.load_page(&piece.id, 0).0, PageState::Pending);
        assert_eq!(fs::read(path.with_extension("danado.json")).unwrap(), b"{roto");

        fs::write(&path, b"{roto2").unwrap();
        library.retry_page(&piece.id, 0).unwrap();
        assert_eq!(library.load_page(&piece.id, 0).0, PageState::Pending);
        assert_eq!(fs::read(path.with_extension("danado.json")).unwrap(), b"{roto");
        assert_eq!(fs::read(path.with_extension("danado-2.json")).unwrap(), b"{roto2");
    }

    #[test]
    fn damaged_piece_and_set_aside_handle_backups() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("b.png");
        save_png(&file, 2);
        let library = library(dir.path());
        let doc = library.import(&file).unwrap();
        let piece = library.create_piece(&doc.id, "Estudio", vec![0]).unwrap();

        // piece.json dañado o ausente -> usa piece.copia.json.
        let pjson = library.piece_dir(&piece.id).unwrap().join("piece.json");
        assert!(pjson.with_extension("copia.json").exists());
        fs::write(&pjson, b"malo").unwrap();
        assert_eq!(library.piece(&piece.id).unwrap().title, "Estudio");
        assert_eq!(library.list().unwrap().len(), 1);
        fs::remove_file(&pjson).unwrap();
        assert_eq!(library.piece(&piece.id).unwrap().title, "Estudio");
        assert_eq!(library.list().unwrap().len(), 1);
        library.save_piece(&piece).unwrap();

        // Biblioteca vieja sin copia de página sigue funcionando.
        let page = Page { measures: vec![Default::default()], ..Default::default() };
        library.save_page(&piece.id, 0, &page).unwrap();
        let path = library.page_path(&piece.id, 0).unwrap();
        fs::remove_file(path.with_extension("copia.json")).unwrap();
        assert_eq!(library.load_page(&piece.id, 0).0, PageState::Ready);

        // set_aside quita la copia y conserva antes.json.
        library.save_page(&piece.id, 0, &page).unwrap();
        assert!(path.with_extension("copia.json").exists());
        library.set_aside(&piece.id, 0).unwrap();
        assert!(!path.with_extension("copia.json").exists());
        assert!(path.with_extension("antes.json").exists());
        assert_eq!(library.load_page(&piece.id, 0).0, PageState::Pending);
    }

    #[test]
    fn reimport_reuses_identical_doc() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("uno.png");
        let b = dir.path().join("copia.png");
        let c = dir.path().join("distinto.png");
        save_png(&a, 10);
        fs::copy(&a, &b).unwrap();
        save_png(&c, 20);
        let library = library(dir.path());

        let d1 = library.import(&a).unwrap();
        let d2 = library.import(&b).unwrap();
        assert_eq!(d1.id, d2.id);
        let count_docs = || fs::read_dir(library.root.join("docs")).unwrap().count();
        assert_eq!(count_docs(), 1);

        let d3 = library.import(&c).unwrap();
        assert_ne!(d1.id, d3.id);
        assert_eq!(count_docs(), 2);
    }

    #[test]
    fn clean_docs_and_discard_doc_protect_used_and_trashed_docs() {
        let dir = tempfile::tempdir().unwrap();
        let library = library(dir.path());

        let make_doc = |seed: u8| {
            let p = dir.path().join(format!("f{seed}.png"));
            save_png(&p, seed);
            library.import(&p).unwrap()
        };

        // 1. Documento usado por una pieza activa.
        let used = make_doc(1);
        let _active = library.create_piece(&used.id, "Activa", vec![0]).unwrap();
        library.page_image(&used.id, 0, true).unwrap();

        // 2. Documento usado solo por una pieza en la papelera.
        let trashed_doc = make_doc(2);
        let trashed_piece = library.create_piece(&trashed_doc.id, "Papelera", vec![0]).unwrap();
        library.page_image(&trashed_doc.id, 0, true).unwrap();
        library.discard(&trashed_piece.id).unwrap();

        // 3. Huérfano reciente.
        let recent = make_doc(3);

        // 4. Huérfano viejo (> 24 h).
        let old_id = format!("d{}", now().saturating_sub(ORPHAN_MAX_AGE_MS + 60_000));
        let old_dir = library.root.join("docs").join(&old_id);
        fs::create_dir_all(old_dir.join("pages")).unwrap();
        fs::write(old_dir.join("doc.json"), b"{}").unwrap();

        // 5. Carpeta con nombre distinto a `d<dígitos>`.
        let foreign = library.root.join("docs").join("extra");
        fs::create_dir_all(&foreign).unwrap();

        // discard_doc no borra usados ni en papelera ni nombres raros.
        library.discard_doc(&used.id).unwrap();
        library.discard_doc(&trashed_doc.id).unwrap();
        assert!(library.discard_doc("extra").is_err());
        assert!(library.discard_doc("../pieces").is_err());
        assert!(library.root.join("docs").join(&used.id).exists());
        assert!(library.root.join("docs").join(&trashed_doc.id).exists());

        // clean_docs borra huérfano viejo, conserva reciente/activo/extra, y solo quita pages/ del de papelera.
        library.clean_docs().unwrap();
        assert!(!old_dir.exists(), "huérfano viejo debía borrarse");
        assert!(library.root.join("docs").join(&recent.id).exists(), "huérfano reciente no debía borrarse");
        assert!(library.root.join("docs").join(&used.id).join("pages").exists());
        assert!(foreign.exists());
        let tdir = library.root.join("docs").join(&trashed_doc.id);
        assert!(tdir.join("source.png").exists() && tdir.join("doc.json").exists());
        assert!(!tdir.join("pages").exists(), "pages/ del documento en papelera debía borrarse");
        // La papelera conserva la pieza y las páginas se pueden regenerar.
        assert!(library.root.join("trash").join(&trashed_piece.id).join("piece.json").exists());
        assert!(library.page_image(&trashed_doc.id, 0, false).unwrap().exists());

        // discard_doc sí borra el huérfano reciente.
        library.discard_doc(&recent.id).unwrap();
        assert!(!library.root.join("docs").join(&recent.id).exists());
    }

    #[test]
    fn unreadable_piece_blocks_doc_deletion() {
        let dir = tempfile::tempdir().unwrap();
        let library = library(dir.path());
        let f1 = dir.path().join("x.png");
        save_png(&f1, 30);
        let recent = library.import(&f1).unwrap();
        let old_id = format!("d{}", now().saturating_sub(ORPHAN_MAX_AGE_MS + 60_000));
        let old_dir = library.root.join("docs").join(&old_id);
        fs::create_dir_all(&old_dir).unwrap();

        // Pieza ilegible en pieces/ (sin copia): no se borra nada.
        let bad_piece = library.root.join("pieces").join("p999");
        fs::create_dir_all(&bad_piece).unwrap();
        fs::write(bad_piece.join("piece.json"), b"{ilegible").unwrap();
        assert!(library.clean_docs().is_err());
        assert!(library.discard_doc(&recent.id).is_err());
        assert!(old_dir.exists() && library.root.join("docs").join(&recent.id).exists());
        fs::remove_dir_all(&bad_piece).unwrap();

        // Pieza ilegible en trash/ (sin copia): tampoco se borra nada.
        let bad_trash = library.root.join("trash").join("p998");
        fs::create_dir_all(&bad_trash).unwrap();
        fs::write(bad_trash.join("piece.json"), b"{ilegible").unwrap();
        assert!(library.clean_docs().is_err());
        assert!(library.discard_doc(&recent.id).is_err());
        assert!(old_dir.exists() && library.root.join("docs").join(&recent.id).exists());

        // Si su piece.copia.json sí es legible, la limpieza funciona y protege ese documento.
        let backup_piece = Piece {
            id: "p998".into(), title: "Respaldada".into(), doc: recent.id.clone(), pages: vec![0],
            bpm: 80.0, instrument: "violin".into(), part: 0, repeats: true, created: 1, opened: 1,
        };
        write_json(&bad_trash.join("piece.copia.json"), &backup_piece).unwrap();
        library.clean_docs().unwrap();
        assert!(!old_dir.exists(), "huérfano viejo debía borrarse cuando la copia es legible");
        assert!(library.root.join("docs").join(&recent.id).join("source.png").exists());
    }
}
