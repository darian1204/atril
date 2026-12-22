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

/// El proceso que lee ahora, para poder cerrarlo desde fuera.
#[cfg(not(target_os = "android"))]
type Running = Arc<Mutex<(bool, Option<Child>)>>;

struct Process {
    #[cfg(not(target_os = "android"))]
    running: Running,
    input: Box<dyn Write + Send>,
    output: Box<dyn BufRead + Send>,
}

#[cfg(not(target_os = "android"))]
impl Drop for Process {
    fn drop(&mut self) {
        kill(&mut self.running.lock().unwrap_or_else(|e| e.into_inner()).1);
    }
}

#[cfg(not(target_os = "android"))]
fn kill(child: &mut Option<Child>) {
    if let Some(mut child) = child.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Process {
    /// El servicio tarda unos segundos en arrancar, o en volver si Android lo cerró.
    #[cfg(target_os = "android")]
    fn start(source: &Source) -> Result<Self> {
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
        let output = Box::new(BufReader::new(stream.try_clone().map_err(|e| e.to_string())?));
        let mut process = Process { input: Box::new(stream), output };
        process.answer()?;
        Ok(process)
    }

    #[cfg(not(target_os = "android"))]
    fn start(source: &Source, running: &Running) -> Result<Self> {
        let mut slot = running.lock().unwrap_or_else(|e| e.into_inner());
        if slot.0 {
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
        slot.1 = Some(child);
        drop(slot);
        let mut process = Process { running: running.clone(), input, output };
        process.answer()?;
        Ok(process)
    }

    fn answer(&mut self) -> Result<Value> {
        let mut line = String::new();
        self.output.read_line(&mut line).map_err(|e| e.to_string())?;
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
                            let started = Process::start(&source);
                            #[cfg(not(target_os = "android"))]
                            let started = Process::start(&source, &slot);
                            process = Some(started?);
                        }
                        read(process.as_mut().ok_or("Sin lector")?, &library, &piece, index, tell)
                    })();
                    // Se cerró a propósito: la página queda pendiente para cuando Atril vuelva a abrir.
                    #[cfg(not(target_os = "android"))]
                    {
                        let stopped = || slot.lock().unwrap_or_else(|e| e.into_inner()).0;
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
        let mut slot = self.running.lock().unwrap_or_else(|e| e.into_inner());
        slot.0 = stopped;
        if stopped {
            kill(&mut slot.1);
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
