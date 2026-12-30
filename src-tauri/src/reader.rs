//! Lectura de partituras en segundo plano con homr.
//!
//! En la PC el lector de Python (`reader/`) es un proceso hijo. En la tablet vive
//! en un servicio de la app (`LectorService.kt`) y se le habla por un socket.
//! El protocolo es el mismo.

use crate::library::{Library, PageState, Result};
use atril_core::{check, Page, musicxml, snap};
use serde::Serialize;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
#[cfg(not(target_os = "android"))]
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub piece: String,
    pub index: usize,
    pub state: PageState,
    pub message: Option<String>,
    /// Avance dentro de la página, de 0 a 1. Solo viene mientras se lee.
    pub fraction: Option<f64>,
}

#[derive(Default)]
struct Queue {
    /// Piezas por leer; la última que se abre va primero.
    pieces: Vec<String>,
    current: Option<(String, usize)>,
}

pub struct Reader {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    #[cfg(not(target_os = "android"))]
    running: Running,
}

/// Dónde está el lector.
pub enum Source {
    #[cfg(not(target_os = "android"))]
    Program { python: PathBuf, script: PathBuf },
    #[cfg(target_os = "android")]
    Service(PathBuf),
}

/// Tiempo sin recibir ninguna línea antes de considerar trabado al lector.
const READ_TIMEOUT_SECS: u64 = 300;
const TIMEOUT_ERROR: &str = "El lector se trabó y se cerró; intenta leer la página otra vez";

/// El proceso que lee ahora, para poder cerrarlo desde fuera.
#[cfg(not(target_os = "android"))]
#[derive(Default)]
struct Slot {
    stopped: bool,
    child: Option<Child>,
    generation: u64,
}

#[cfg(not(target_os = "android"))]
type Running = Arc<Mutex<Slot>>;

#[cfg(not(target_os = "android"))]
struct WatchState {
    waiting: bool,
    epoch: u64,
    timed_out: bool,
    closed: bool,
}

/// Cuenta segundos mientras se espera una línea (durmiendo de a 1 s para tolerar suspensión).
#[cfg(not(target_os = "android"))]
struct Watchdog {
    state: Arc<(Mutex<WatchState>, Condvar)>,
    handle: Option<std::thread::JoinHandle<()>>,
}

#[cfg(not(target_os = "android"))]
impl Watchdog {
    fn new(running: Running, generation: u64, limit_secs: u64) -> Self {
        let state = Arc::new((
            Mutex::new(WatchState { waiting: false, epoch: 0, timed_out: false, closed: false }),
            Condvar::new(),
        ));
        let shared = state.clone();
        let handle = std::thread::Builder::new()
            .name("atril-vigilante".into())
            .spawn(move || {
                let (lock, wake) = &*shared;
                let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
                let mut elapsed = 0u64;
                let mut seen_epoch = st.epoch;
                loop {
                    if st.closed {
                        return;
                    }
                    if !st.waiting {
                        elapsed = 0;
                        st = wake.wait(st).unwrap_or_else(|e| e.into_inner());
                        seen_epoch = st.epoch;
                        continue;
                    }
                    if st.epoch != seen_epoch {
                        elapsed = 0;
                        seen_epoch = st.epoch;
                    }
                    if elapsed >= limit_secs {
                        st.timed_out = true;
                        st.waiting = false;
                        drop(st);
                        kill_if(&running, generation);
                        return;
                    }
                    // Duerme 1 s por vuelta: si la PC se suspende, ese salto cuenta como un solo segundo.
                    let (next, result) = wake
                        .wait_timeout(st, std::time::Duration::from_secs(1))
                        .unwrap_or_else(|e| e.into_inner());
                    st = next;
                    if st.closed {
                        return;
                    }
                    if !st.waiting || st.epoch != seen_epoch {
                        elapsed = 0;
                        seen_epoch = st.epoch;
                    } else if result.timed_out() {
                        elapsed += 1;
                    }
                }
            })
            .expect("no se pudo crear el vigilante del lector");
        Self { state, handle: Some(handle) }
    }

    fn arm(&self) {
        let mut st = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
        st.waiting = true;
        st.epoch += 1;
        self.state.1.notify_one();
    }

    fn disarm(&self) -> bool {
        let mut st = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
        st.waiting = false;
        self.state.1.notify_one();
        st.timed_out
    }
}

#[cfg(not(target_os = "android"))]
impl Drop for Watchdog {
    fn drop(&mut self) {
        {
            let mut st = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
            st.closed = true;
            st.waiting = false;
            self.state.1.notify_one();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

struct Process {
    #[cfg(not(target_os = "android"))]
    running: Running,
    #[cfg(not(target_os = "android"))]
    generation: u64,
    #[cfg(not(target_os = "android"))]
    watchdog: Watchdog,
    input: Box<dyn Write + Send>,
    output: Box<dyn BufRead + Send>,
}

#[cfg(not(target_os = "android"))]
impl Drop for Process {
    fn drop(&mut self) {
        kill_if(&self.running, self.generation);
    }
}

#[cfg(not(target_os = "android"))]
fn kill_child(mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Mata solo al hijo de `generation`, fuera del candado para no bloquear `stop()`.
#[cfg(not(target_os = "android"))]
fn kill_if(running: &Running, generation: u64) {
    let child = {
        let mut slot = running.lock().unwrap_or_else(|e| e.into_inner());
        if slot.generation == generation { slot.child.take() } else { None }
    };
    if let Some(child) = child {
        kill_child(child);
    }
}

impl Process {
    /// El servicio tarda unos segundos en arrancar, o en volver si Android lo cerró.
    #[cfg(target_os = "android")]
    fn start(source: &Source, timeout_secs: u64) -> Result<Self> {
        use std::os::unix::net::UnixStream;
        let Source::Service(path) = source;
        let start = std::time::Instant::now();
        let stream = loop {
            match UnixStream::connect(path) {
                Ok(stream) => break stream,
                Err(e) if start.elapsed().as_secs() > 90 => return Err(format!("El lector no respondió: {e}")),
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(300)),
            }
        };
        let read = stream.try_clone().map_err(|e| e.to_string())?;
        read.set_read_timeout(Some(std::time::Duration::from_secs(timeout_secs)))
            .map_err(|e| e.to_string())?;
        let output = Box::new(BufReader::new(read));
        let mut process = Process { input: Box::new(stream), output };
        process.answer()?;
        Ok(process)
    }

    #[cfg(not(target_os = "android"))]
    fn start(source: &Source, running: &Running, timeout_secs: u64) -> Result<Self> {
        let mut slot = running.lock().unwrap_or_else(|e| e.into_inner());
        if slot.stopped {
            return Err("El lector está detenido".into());
        }
        let Source::Program { python, script } = source;
        if !python.exists() {
            return Err("Falta el lector de partituras (reader/.venv)".into());
        }
        let mut command = Command::new(python);
        command.arg(script).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        command.env("PYTHONIOENCODING", "utf-8").env_remove("PYTHONPATH").env_remove("PYTHONHOME");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // Sin ventana y con prioridad baja, para que el sonido nunca se corte.
            command.creation_flags(0x0800_0000 | 0x0000_4000);
        }
        let mut child = command.spawn().map_err(|e| format!("No se pudo iniciar el lector: {e}"))?;
        let input = Box::new(child.stdin.take().ok_or("Lector sin entrada")?);
        let output = Box::new(BufReader::new(child.stdout.take().ok_or("Lector sin salida")?));
        slot.generation += 1;
        let generation = slot.generation;
        slot.child = Some(child);
        drop(slot);
        let watchdog = Watchdog::new(running.clone(), generation, timeout_secs);
        let mut process = Process { running: running.clone(), generation, watchdog, input, output };
        process.answer()?;
        Ok(process)
    }

    fn answer(&mut self) -> Result<Value> {
        let mut line = String::new();
        #[cfg(not(target_os = "android"))]
        let read = {
            self.watchdog.arm();
            let res = self.output.read_line(&mut line);
            if self.watchdog.disarm() {
                return Err(TIMEOUT_ERROR.into());
            }
            res
        };
        #[cfg(target_os = "android")]
        let read = self.output.read_line(&mut line);
        if let Err(e) = read {
            #[cfg(target_os = "android")]
            if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) {
                return Err(TIMEOUT_ERROR.into());
            }
            return Err(e.to_string());
        }
        if line.is_empty() {
            return Err("El lector se cerró de forma inesperada".into());
        }
        serde_json::from_str(&line).map_err(|e| e.to_string())
    }

    /// Antes de la respuesta el lector manda líneas `{"progress": 0.4}`.
    fn ask(&mut self, request: &Value, tell: impl Fn(f64)) -> Result<Value> {
        writeln!(self.input, "{request}").map_err(|e| e.to_string())?;
        self.input.flush().map_err(|e| e.to_string())?;
        loop {
            let answer = self.answer()?;
            match answer["progress"].as_f64() {
                Some(fraction) => tell(fraction),
                None => return Ok(answer),
            }
        }
    }
}

impl Reader {
    pub fn new(
        library: Arc<Library>,
        source: Source,
        notify: impl Fn(Progress, Option<&Page>) + Send + 'static,
    ) -> Self {
        Self::with_timeout(library, source, READ_TIMEOUT_SECS, notify)
    }

    fn with_timeout(
        library: Arc<Library>,
        source: Source,
        timeout_secs: u64,
        notify: impl Fn(Progress, Option<&Page>) + Send + 'static,
    ) -> Self {
        let queue: Arc<(Mutex<Queue>, Condvar)> = Arc::default();
        let shared = queue.clone();
        #[cfg(not(target_os = "android"))]
        let running = Running::default();
        #[cfg(not(target_os = "android"))]
        let slot = running.clone();
        std::thread::Builder::new()
            .name("atril-lector".into())
            .spawn(move || {
                let mut process: Option<Process> = None;
                loop {
                    let (piece, index) = next(&shared, &library, &mut process);
                    let send = |state, message, page: Option<&Page>| {
                        notify(Progress { piece: piece.clone(), index, state, message, fraction: None }, page)
                    };
                    send(PageState::Reading, None, None);
                    let tell = |fraction| {
                        let (piece, state) = (piece.clone(), PageState::Reading);
                        notify(Progress { piece, index, state, message: None, fraction: Some(fraction) }, None)
                    };
                    let result = (|| {
                        if process.is_none() {
                            #[cfg(target_os = "android")]
                            let started = Process::start(&source, timeout_secs);
                            #[cfg(not(target_os = "android"))]
                            let started = Process::start(&source, &slot, timeout_secs);
                            process = Some(started?);
                        }
                        read(process.as_mut().ok_or("Sin lector")?, &library, &piece, index, tell)
                    })();
                    // Se cerró a propósito: la página queda pendiente para cuando Atril vuelva a abrir.
                    #[cfg(not(target_os = "android"))]
                    {
                        let stopped = || slot.lock().unwrap_or_else(|e| e.into_inner()).stopped;
                        if result.is_err() && stopped() {
                            process = None;
                            while stopped() {
                                std::thread::sleep(std::time::Duration::from_millis(200));
                            }
                            shared.0.lock().unwrap_or_else(|e| e.into_inner()).current = None;
                            continue;
                        }
                    }
                    match result {
                        // La pieza pudo ir a la papelera mientras se leía.
                        _ if library.piece(&piece).is_err() => {}
                        Ok(page) if page.measures.is_empty() => send(PageState::Empty, None, None),
                        Ok(page) => send(PageState::Ready, None, Some(&page)),
                        Err(e) => {
                            process = None;
                            if let Ok(path) = library.page_path(&piece, index) {
                                let _ = std::fs::write(path.with_extension("error"), &e);
                            }
                            send(PageState::Error, Some(e), None);
                        }
                    }
                    shared.0.lock().unwrap_or_else(|e| e.into_inner()).current = None;
                }
            })
            .expect("no se pudo crear el hilo del lector");
        Self {
            queue,
            #[cfg(not(target_os = "android"))]
            running,
        }
    }

    /// Cierra el lector y no lo deja volver: Windows no puede reemplazar archivos en uso.
    #[cfg(not(target_os = "android"))]
    pub fn stop(&self, stopped: bool) {
        let child = {
            let mut slot = self.running.lock().unwrap_or_else(|e| e.into_inner());
            slot.stopped = stopped;
            if stopped { slot.child.take() } else { None }
        };
        if let Some(child) = child {
            kill_child(child);
        }
    }

    pub fn request(&self, piece: &str) {
        let mut queue = self.queue.0.lock().unwrap_or_else(|e| e.into_inner());
        queue.pieces.retain(|p| p != piece);
        queue.pieces.push(piece.to_string());
        self.queue.1.notify_one();
    }

    pub fn current(&self) -> Option<(String, usize)> {
        self.queue.0.lock().unwrap_or_else(|e| e.into_inner()).current.clone()
    }
}

/// Espera la siguiente página pendiente. Al quedarse sin trabajo libera la memoria del lector.
fn next(shared: &(Mutex<Queue>, Condvar), library: &Library, process: &mut Option<Process>) -> (String, usize) {
    let mut queue = shared.0.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        while let Some(id) = queue.pieces.last().cloned() {
            let pending = library
                .piece(&id)
                .ok()
                .and_then(|p| (0..p.pages.len()).find(|&i| library.load_page(&id, i).0 == PageState::Pending));
            if let Some(index) = pending {
                queue.current = Some((id.clone(), index));
                return (id, index);
            }
            queue.pieces.pop();
        }
        *process = None;
        queue = shared.1.wait(queue).unwrap_or_else(|e| e.into_inner());
    }
}

fn read(process: &mut Process, library: &Library, id: &str, index: usize, tell: impl Fn(f64)) -> Result<Page> {
    let piece = library.piece(id)?;
    let image = library.page_image(&piece.doc, piece.pages[index], false)?;
    // La métrica continúa desde la página anterior.
    let times: Option<Vec<[String; 2]>> = index.checked_sub(1).and_then(|before| {
        let page = library.load_page(id, before).1?;
        let last = page.measures.last()?;
        Some(vec![[last.beats.to_string(), last.beat_type.to_string()]; page.parts.len()])
    });
    let out = library.piece_dir(id)?.join(format!("{index:04}.raw"));
    let answer = process.ask(&json!({ "image": image, "out": out, "times": times }), tell)?;
    if answer["ok"] != true {
        return Err(format!("El lector falló en esta página ({})", answer["error"].as_str().unwrap_or("sin detalle")));
    }
    let page = if answer["empty"] == true {
        Page::default()
    } else {
        let file = |extension: &str| {
            let mut name = out.clone().into_os_string();
            name.push(extension);
            std::fs::read_to_string(name).map_err(|e| e.to_string())
        };
        let mut page = musicxml::parse(&file(".musicxml")?)?;
        let geometry: snap::Geometry = serde_json::from_str(&file(".json")?).map_err(|e| e.to_string())?;
        check::normalize(&mut page, times.is_none() && answer["printedTime"] != true);
        snap::snap(&mut page, &geometry);
        page
    };
    library.save_original(id, index, &page)?;
    library.save_page(id, index, &page)?;
    Ok(page)
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn python() -> PathBuf {
        let bundled = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../reader/.venv/Scripts/python.exe");
        if bundled.exists() {
            return bundled;
        }
        let path_var = std::env::var_os("PATH").unwrap_or_default();
        for dir in std::env::split_paths(&path_var) {
            for name in ["python.exe", "python3", "python"] {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
        panic!("no se encontró python para las pruebas del lector");
    }

    fn setup_piece(dir: &std::path::Path, pages: Vec<usize>, script_body: &str) -> (Arc<Library>, String, Source) {
        let library = Arc::new(Library::new(dir.join("library"), None).unwrap());
        let img = dir.join("hoja.png");
        image::RgbImage::new(40, 40).save(&img).unwrap();
        let doc = library.import(&img).unwrap();
        let piece = library.create_piece(&doc.id, "Prueba", pages).unwrap();
        let script = dir.join("falso.py");
        std::fs::write(&script, script_body).unwrap();
        (library, piece.id, Source::Program { python: python(), script })
    }

    /// Un lector que se queda callado muere al vencer el límite, deja .error y la cola sigue con un proceso nuevo.
    #[test]
    fn hung_reader_times_out_and_queue_continues() {
        let dir = tempfile::tempdir().unwrap();
        let script = r#"
import json, sys, time
print(json.dumps({"ok": True}), flush=True)
for line in sys.stdin:
    req = json.loads(line)
    if req["out"].endswith("0000.raw"):
        time.sleep(60)
    else:
        print(json.dumps({"ok": True, "empty": True}), flush=True)
"#;
        let (library, piece, source) = setup_piece(dir.path(), vec![0, 0], script);
        let (tx, rx) = mpsc::channel();
        let reader = Reader::with_timeout(library.clone(), source, 2, move |p, _| {
            let _ = tx.send(p);
        });
        reader.request(&piece);

        let mut p0 = None;
        let mut p1 = None;
        let deadline = Instant::now() + Duration::from_secs(15);
        while (p0.is_none() || p1.is_none()) && Instant::now() < deadline {
            if let Ok(msg) = rx.recv_timeout(Duration::from_millis(200)) {
                if msg.index == 0 && msg.state == PageState::Error {
                    p0 = Some(msg);
                } else if msg.index == 1 && msg.state == PageState::Empty {
                    p1 = Some(msg);
                }
            }
        }
        let p0 = p0.expect("la página 0 no marcó error por límite");
        assert!(p1.is_some(), "la cola no continuó con la página 1");
        assert_eq!(p0.message.as_deref(), Some(TIMEOUT_ERROR));
        let err_file = library.page_path(&piece, 0).unwrap().with_extension("error");
        assert_eq!(std::fs::read_to_string(err_file).unwrap(), TIMEOUT_ERROR);
        assert_eq!(library.load_page(&piece, 0).0, PageState::Error);
        assert_eq!(library.load_page(&piece, 1).0, PageState::Empty);
    }

    /// El límite también aplica durante el arranque del lector.
    #[test]
    fn hung_reader_at_startup_times_out() {
        let dir = tempfile::tempdir().unwrap();
        let (library, piece, source) = setup_piece(dir.path(), vec![0], "import time\ntime.sleep(60)\n");
        let (tx, rx) = mpsc::channel();
        let reader = Reader::with_timeout(library.clone(), source, 2, move |p, _| {
            let _ = tx.send(p);
        });
        reader.request(&piece);

        let mut failed = None;
        let deadline = Instant::now() + Duration::from_secs(10);
        while failed.is_none() && Instant::now() < deadline {
            if let Ok(msg) = rx.recv_timeout(Duration::from_millis(200))
                && msg.state == PageState::Error
            {
                failed = Some(msg);
            }
        }
        let failed = failed.expect("el arranque trabado no venció");
        assert_eq!(failed.message.as_deref(), Some(TIMEOUT_ERROR));
        assert_eq!(library.load_page(&piece, 0).0, PageState::Error);
    }

    /// Un lector lento que manda progreso constante reinicia la cuenta y no se mata.
    #[test]
    fn slow_steady_progress_does_not_time_out() {
        let dir = tempfile::tempdir().unwrap();
        let script = r#"
import json, sys, time
print(json.dumps({"ok": True}), flush=True)
for line in sys.stdin:
    for step in (0.2, 0.4, 0.6, 0.8):
        time.sleep(0.8)
        print(json.dumps({"progress": step}), flush=True)
    time.sleep(0.8)
    print(json.dumps({"ok": True, "empty": True}), flush=True)
"#;
        let (library, piece, source) = setup_piece(dir.path(), vec![0], script);
        let (tx, rx) = mpsc::channel();
        // Total ~4 s con pausas de 0.8 s y límite de 2 s: debe sobrevivir gracias al progreso.
        let reader = Reader::with_timeout(library.clone(), source, 2, move |p, _| {
            let _ = tx.send(p);
        });
        reader.request(&piece);

        let mut ticks = 0;
        let mut done = None;
        let deadline = Instant::now() + Duration::from_secs(15);
        while done.is_none() && Instant::now() < deadline {
            if let Ok(msg) = rx.recv_timeout(Duration::from_millis(200)) {
                if msg.fraction.is_some() {
                    ticks += 1;
                } else if matches!(msg.state, PageState::Empty | PageState::Ready | PageState::Error) {
                    done = Some(msg);
                }
            }
        }
        let done = done.expect("no terminó");
        assert_eq!(done.state, PageState::Empty, "murió pese a mandar progreso: {:?}", done.message);
        assert_eq!(ticks, 4);
    }

    /// `stop(true)` no queda bloqueado por el vigilante y deja la página pendiente.
    #[test]
    fn stop_keeps_page_pending_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let script = r#"
import json, sys, time
print(json.dumps({"ok": True}), flush=True)
for line in sys.stdin:
    print(json.dumps({"progress": 0.1}), flush=True)
    time.sleep(60)
"#;
        let (library, piece, source) = setup_piece(dir.path(), vec![0], script);
        let (tx, rx) = mpsc::channel();
        let reader = Reader::with_timeout(library.clone(), source, 30, move |p, _| {
            let _ = tx.send(p);
        });
        reader.request(&piece);

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut started = false;
        while !started && Instant::now() < deadline {
            if let Ok(msg) = rx.recv_timeout(Duration::from_millis(100))
                && msg.fraction.is_some()
            {
                started = true;
            }
        }
        assert!(started, "el lector falso no arrancó");
        let t0 = Instant::now();
        reader.stop(true);
        assert!(t0.elapsed() < Duration::from_secs(2), "stop() se quedó bloqueado");
        std::thread::sleep(Duration::from_millis(300));
        assert!(!library.page_path(&piece, 0).unwrap().with_extension("error").exists());
        assert_eq!(library.load_page(&piece, 0).0, PageState::Pending);
    }
}
