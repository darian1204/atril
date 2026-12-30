mod library;
mod reader;
#[cfg(not(target_os = "android"))]
mod update;

use atril_audio::{Command, INSTRUMENTS, Player};
use atril_core::{Page, check, edit, timeline};
use library::{Doc, Library, PageState, Piece, PieceCard, Result};
use reader::{Reader, Source};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use tauri::{AppHandle, Emitter, Manager, State};

/// La pieza abierta, con sus páginas ya corregidas y el historial para deshacer.
struct Open {
    piece: Piece,
    pages: Vec<Option<Page>>,
    undo: Vec<(usize, Page)>,
}

struct App {
    library: Arc<Library>,
    reader: Reader,
    player: std::result::Result<Player, String>,
    open: Arc<Mutex<Option<Open>>>,
}

impl App {
    fn open(&self) -> MutexGuard<'_, Option<Open>> {
        self.open.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn send(&self, command: Command) {
        if let Ok(player) = &self.player {
            player.send(command);
        }
    }
}

const CLOSED: &str = "No hay una partitura abierta";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PageView {
    index: usize,
    image: Option<PathBuf>,
    width: u32,
    height: u32,
    state: PageState,
    data: Option<Page>,
    suspicious: Vec<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PieceView {
    piece: Piece,
    pages: Vec<PageView>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TimelineView {
    steps: Vec<timeline::Step>,
    cursor: Vec<timeline::CursorPoint>,
    end: i64,
    parts: Vec<u8>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EditView {
    page: PageView,
    selected: Option<u32>,
    can_undo: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PositionView {
    tick: f64,
    from: f64,
    to: f64,
    region: Option<(i64, i64)>,
    playing: bool,
    rate: f64,
    settled: bool,
    no_audio: bool,
}

fn view(library: &Library, piece: &Piece, index: usize, state: PageState, data: Option<Page>) -> PageView {
    let image = library.page_image(&piece.doc, piece.pages[index], false).ok();
    let (width, height) = image.as_ref().and_then(|p| image::image_dimensions(p).ok()).unwrap_or((1900, 2600));
    let suspicious = data.as_ref().map_or(Vec::new(), |d| check::suspicious(d, piece.part, index == 0));
    PageView { index, image, width, height, state, data, suspicious }
}

#[tauri::command(async)]
fn library_list(app: State<App>) -> Result<Vec<PieceCard>> {
    app.library.list()
}

#[tauri::command(async)]
fn doc_import(handle: AppHandle, app: State<App>, path: String) -> Result<Doc> {
    #[cfg(target_os = "android")]
    if path.starts_with("content://") {
        let copy = copy_shared(&handle, &path)?;
        let result = app.library.import(&copy);
        let _ = std::fs::remove_file(copy);
        return result;
    }
    let _ = handle;
    app.library.import(&PathBuf::from(path))
}

/// Android entrega permisos, no rutas: se copia el archivo con su nombre.
#[cfg(target_os = "android")]
fn copy_shared(handle: &AppHandle, uri: &str) -> Result<PathBuf> {
    use std::io::{Read, Seek};
    use tauri_plugin_fs::{FilePath, FsExt, OpenOptions};
    let missing = |_| "No encontré el archivo".to_string();
    let source: FilePath = uri.parse().map_err(|_| "No encontré el archivo".to_string())?;
    let mut options = OpenOptions::new();
    options.read(true);
    let mut file = handle.fs().open(source, options).map_err(missing)?;
    let mut start = [0u8; 12];
    let count = file.read(&mut start).map_err(missing)?;
    // El nombre puede venir sin extensión; el contenido no engaña.
    let extension = match &start[..count] {
        [b'%', b'P', b'D', b'F', ..] => "pdf",
        [0x89, b'P', b'N', b'G', ..] => "png",
        [0xFF, 0xD8, ..] => "jpg",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P'] => "webp",
        [b'B', b'M', ..] => "bmp",
        _ => return Err("Solo se pueden agregar PDF o imágenes (PNG, JPG, WEBP, BMP)".into()),
    };
    let name = handle.path().file_name(uri).unwrap_or_default().replace(['/', '\\', '\0'], " ");
    let stem = PathBuf::from(&name).file_stem().map_or("Partitura".into(), |s| s.to_string_lossy().to_string());
    let folder = handle.path().app_cache_dir().map_err(|e| e.to_string())?.join("importar");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let path = folder.join(format!("{stem}.{extension}"));
    file.rewind().map_err(missing)?;
    let mut copy = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    std::io::copy(&mut file, &mut copy).map_err(|e| e.to_string())?;
    Ok(path)
}

#[tauri::command(async)]
fn doc_thumb(app: State<App>, doc: String, page: usize) -> Result<PathBuf> {
    app.library.page_image(&doc, page, true)
}

#[tauri::command(async)]
fn doc_discard(app: State<App>, id: String) -> Result<()> {
    app.library.discard_doc(&id)
}

#[tauri::command(async)]
fn piece_create(app: State<App>, doc: String, title: String, pages: Vec<usize>) -> Result<Piece> {
    let piece = app.library.create_piece(&doc, &title, pages)?;
    app.reader.request(&piece.id);
    Ok(piece)
}

#[tauri::command(async)]
fn piece_rename(app: State<App>, id: String, title: String) -> Result<()> {
    let mut piece = app.library.piece(&id)?;
    if title.trim().is_empty() {
        return Err("Escribe un título".into());
    }
    piece.title = title.trim().to_string();
    app.library.save_piece(&piece)
}

#[tauri::command(async)]
fn piece_discard(app: State<App>, id: String) -> Result<()> {
    app.library.discard(&id)
}

#[tauri::command(async)]
fn piece_open(app: State<App>, id: String) -> Result<PieceView> {
    let mut piece = app.library.piece(&id)?;
    piece.opened = library::now();
    app.library.save_piece(&piece)?;
    app.send(Command::Pause);
    app.send(Command::Loop(None));
    app.send(Command::Seek(0));
    // Se registra la pieza antes de revisar el disco para no perder páginas recién leídas.
    *app.open() = Some(Open { piece: piece.clone(), pages: vec![None; piece.pages.len()], undo: Vec::new() });
    let current = app.reader.current();
    let mut pages = Vec::new();
    for index in 0..piece.pages.len() {
        let (mut state, data) = app.library.load_page(&id, index);
        if state == PageState::Pending && current.as_ref().is_some_and(|c| c.0 == id && c.1 == index) {
            state = PageState::Reading;
        }
        if let (Some(open), Some(page)) = (app.open().as_mut(), &data) {
            open.pages[index] = Some(page.clone());
        }
        pages.push(view(&app.library, &piece, index, state, data));
    }
    if pages.iter().any(|p| p.state == PageState::Pending) {
        app.reader.request(&id);
    }
    Ok(PieceView { piece, pages })
}

#[tauri::command(async)]
fn piece_close(app: State<App>) {
    app.send(Command::Pause);
    *app.open() = None;
}

/// Vuelve a leer una página que falló.
#[tauri::command(async)]
fn page_retry(app: State<App>, id: String, index: usize) -> Result<()> {
    app.library.retry_page(&id, index)?;
    app.reader.request(&id);
    Ok(())
}

/// Lee otra vez una página de la pieza abierta. Sus correcciones se apartan.
#[tauri::command(async)]
fn page_reread(app: State<App>, index: usize) -> Result<()> {
    let mut guard = app.open();
    let open = guard.as_mut().ok_or(CLOSED)?;
    if open.pages.get(index).is_none() {
        return Err("La página no existe".into());
    }
    app.library.set_aside(&open.piece.id, index)?;
    open.pages[index] = None;
    open.undo.clear();
    app.reader.request(&open.piece.id);
    Ok(())
}

/// Guarda los ajustes de la pieza y prepara lo que va a sonar.
#[tauri::command(async)]
fn prepare(
    app: State<App>,
    bpm: f64,
    speed: f64,
    instrument: String,
    part: usize,
    repeats: bool,
) -> Result<TimelineView> {
    let mut guard = app.open();
    let open = guard.as_mut().ok_or(CLOSED)?;
    let &(_, program, transpose) =
        INSTRUMENTS.iter().find(|i| i.0 == instrument).ok_or("Ese instrumento no existe")?;
    let bpm = if bpm.is_finite() { bpm.clamp(20.0, 300.0) } else { 80.0 };
    let changed = &mut open.piece;
    if (changed.bpm, changed.part, changed.repeats) != (bpm, part, repeats) || changed.instrument != instrument {
        (changed.bpm, changed.part, changed.repeats, changed.instrument) = (bpm, part, repeats, instrument);
        app.library.save_piece(changed)?;
    }
    let ready: Vec<(usize, &Page)> =
        open.pages.iter().enumerate().filter_map(|(i, p)| Some((i, p.as_ref()?))).collect();
    let pages: Vec<&Page> = ready.iter().map(|r| r.1).collect();
    let mut t = timeline::build(&pages, timeline::Options { part, repeats, transpose, bpm });
    // De páginas ya leídas a páginas de la pieza.
    t.steps.iter_mut().for_each(|s| s.page = ready[s.page].0);
    t.cursor.iter_mut().for_each(|c| c.page = ready[c.page].0);
    let mut parts: Vec<u8> = Vec::new();
    for page in &pages {
        for (i, p) in page.parts.iter().enumerate() {
            match parts.get_mut(i) {
                Some(staves) => *staves = (*staves).max(p.staves),
                None => parts.push(p.staves),
            }
        }
    }
    let result = TimelineView { steps: t.steps.clone(), cursor: t.cursor.clone(), end: t.end, parts };
    app.send(Command::Program(program));
    app.send(Command::Tempo(bpm * speed.clamp(0.1, 3.0)));
    app.send(Command::Load(Arc::new(t)));
    Ok(result)
}

fn edited(app: &App, open: &Open, index: usize, selected: Option<u32>) -> Result<EditView> {
    let page = open.pages[index].as_ref().ok_or("La página no está leída")?;
    app.library.save_page(&open.piece.id, index, page)?;
    Ok(EditView {
        page: view(&app.library, &open.piece, index, PageState::Ready, Some(page.clone())),
        selected,
        can_undo: !open.undo.is_empty(),
    })
}

#[tauri::command(async)]
fn page_edit(app: State<App>, index: usize, change: edit::Edit) -> Result<EditView> {
    let mut guard = app.open();
    let open = guard.as_mut().ok_or(CLOSED)?;
    let page = open.pages.get_mut(index).and_then(Option::as_mut).ok_or("La página no está leída")?;
    let before = page.clone();
    let selected = match edit::apply(page, &change) {
        Ok(selected) => selected,
        Err(e) => {
            *page = before;
            return Err(e);
        }
    };
    open.undo.push((index, before));
    if open.undo.len() > 200 {
        open.undo.remove(0);
    }
    edited(&app, open, index, selected)
}

#[tauri::command(async)]
fn page_undo(app: State<App>) -> Result<EditView> {
    let mut guard = app.open();
    let open = guard.as_mut().ok_or(CLOSED)?;
    let (index, page) = open.undo.pop().ok_or("No hay nada que deshacer")?;
    open.pages[index] = Some(page);
    edited(&app, open, index, None)
}

/// Revisión de compases para la parte elegida.
#[tauri::command(async)]
fn check_pages(app: State<App>) -> Result<Vec<Vec<bool>>> {
    let guard = app.open();
    let open = guard.as_ref().ok_or(CLOSED)?;
    Ok(open
        .pages
        .iter()
        .enumerate()
        .map(|(i, p)| p.as_ref().map_or(Vec::new(), |p| check::suspicious(p, open.piece.part, i == 0)))
        .collect())
}

#[tauri::command]
fn play(app: State<App>, count_in: u32, until: Option<i64>) -> Result<()> {
    let player = app.player.as_ref().map_err(Clone::clone)?;
    if player.failed() {
        return Err("No encontré bocinas ni audífonos conectados".into());
    }
    player.send(Command::Play { count_in: count_in.min(12), until });
    Ok(())
}

#[tauri::command]
fn pause(app: State<App>) {
    app.send(Command::Pause);
}

#[tauri::command]
fn seek(app: State<App>, tick: i64) {
    app.send(Command::Seek(tick));
}

#[tauri::command]
fn tempo(app: State<App>, bpm: f64) {
    if bpm.is_finite() {
        app.send(Command::Tempo(bpm));
    }
}

#[tauri::command]
fn set_loop(app: State<App>, region: Option<(i64, i64)>) {
    app.send(Command::Loop(region));
}

#[tauri::command]
fn mute(app: State<App>, staff: u8, muted: bool) {
    app.send(Command::Mute { staff, muted });
}

#[tauri::command]
fn metronome(app: State<App>, on: bool) {
    app.send(Command::Metronome(on));
}

#[tauri::command]
fn volume(app: State<App>, value: f32) {
    if value.is_finite() {
        app.send(Command::Volume(value));
    }
}

/// Suena una nota escrita con el instrumento actual.
#[tauri::command]
fn preview(app: State<App>, midi: i32, clef_octave: Option<i8>) {
    let transpose = app
        .open()
        .as_ref()
        .and_then(|o| INSTRUMENTS.iter().find(|i| i.0 == o.piece.instrument))
        .map_or(0, |i| i.2);
    let shift = atril_core::effective_transpose(transpose, clef_octave.unwrap_or(0));
    app.send(Command::Preview((midi + shift).clamp(0, 127) as u8));
}

#[tauri::command]
fn position(app: State<App>) -> PositionView {
    let (p, no_audio) = match &app.player {
        Ok(player) => (player.position(), player.failed()),
        Err(_) => (Default::default(), true),
    };
    PositionView {
        tick: p.tick,
        from: p.from,
        to: p.to,
        region: p.region,
        playing: p.playing,
        rate: p.rate,
        settled: p.settled,
        no_audio,
    }
}

/// Primera ruta que existe: la instalada o la de desarrollo.
#[cfg(not(target_os = "android"))]
fn find(handle: &AppHandle, installed: &str, development: &str) -> PathBuf {
    let development = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(development);
    match handle.path().resource_dir().map(|d| d.join(installed)) {
        Ok(path) if path.exists() => path,
        _ => development,
    }
}

/// Lo que la app necesita del disco: PDFium, el lector y el banco de sonidos.
#[cfg(not(target_os = "android"))]
fn tools(handle: &AppHandle) -> tauri::Result<(PathBuf, Source, PathBuf)> {
    Ok((
        find(handle, "pdfium.dll", "vendor/pdfium/bin/pdfium.dll"),
        Source::Program {
            python: find(handle, "reader/python/python.exe", "reader/.venv/Scripts/python.exe"),
            script: find(handle, "reader/lector.py", "reader/lector.py"),
        },
        find(handle, "GeneralUser-GS.sf2", "assets/GeneralUser-GS.sf2"),
    ))
}

/// `MainActivity.kt` saca los sonidos del APK antes de arrancar y levanta el lector.
#[cfg(target_os = "android")]
fn tools(handle: &AppHandle) -> tauri::Result<(PathBuf, Source, PathBuf)> {
    let files = handle.path().app_data_dir()?.join("files");
    Ok(("libpdfium.so".into(), Source::Service(files.join("lector.sock")), files.join("GeneralUser-GS.sf2")))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(target_os = "android")]
    let builder = builder.plugin(tauri_plugin_fs::init());
    // Va primero: una segunda ventana leería y guardaría la misma biblioteca.
    #[cfg(not(target_os = "android"))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    }));
    #[cfg(not(target_os = "android"))]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    builder
        .plugin(tauri_plugin_dialog::init())
        .setup(|setup| {
            let handle = setup.handle().clone();
            let root = match std::env::var_os("ATRIL_LIBRARY") {
                Some(path) => PathBuf::from(path),
                None => handle.path().app_data_dir()?.join("library"),
            };
            handle.asset_protocol_scope().allow_directory(&root, true)?;
            let (pdfium, source, sounds) = tools(&handle)?;
            let library = Arc::new(Library::new(root, Some(pdfium))?);
            let open: Arc<Mutex<Option<Open>>> = Arc::default();

            let (notify, shared, books) = (handle.clone(), open.clone(), library.clone());
            let reader = Reader::new(
                library.clone(),
                source,
                move |progress, page| {
                    if progress.fraction.is_some() {
                        let _ = notify.emit("reading", &progress);
                        return;
                    }
                    let mut current = None;
                    if let Some(open) = shared.lock().unwrap_or_else(|e| e.into_inner()).as_mut()
                        && open.piece.id == progress.piece
                    {
                        if let Some(page) = page {
                            open.pages[progress.index] = Some(page.clone());
                        }
                        current = Some(open.piece.clone());
                    }
                    if let Some(piece) = current {
                        let page = view(&books, &piece, progress.index, progress.state, page.cloned());
                        let _ = notify.emit("page", (&page, &progress.message));
                    }
                    let _ = notify.emit("reading", &progress);
                },
            );
            library.refresh_old_readings()?;
            // Limpieza de documentos huérfanos y cachés de la papelera en segundo plano.
            let clean = library.clone();
            std::thread::spawn(move || {
                if let Err(e) = clean.clean_docs() {
                    eprintln!("limpieza de documentos: {e}");
                }
            });
            // Retoma lo que quedó a medias al cerrar; la más reciente se lee primero.
            for card in library.list()?.iter().rev().filter(|c| c.read < c.piece.pages.len()) {
                reader.request(&card.piece.id);
            }
            let player = Player::new(&sounds);
            setup.manage(App { library, reader, player, open });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            library_list, doc_import, doc_thumb, doc_discard, piece_create, piece_rename, piece_discard, piece_open,
            piece_close, page_retry, page_reread, prepare, page_edit, page_undo, check_pages, play, pause, seek, tempo,
            set_loop, mute, metronome, volume, preview, position,
            #[cfg(not(target_os = "android"))]
            update::update_check,
            #[cfg(not(target_os = "android"))]
            update::update_install
        ])
        .run(tauri::generate_context!())
        .expect("Atril no pudo iniciar");
}
