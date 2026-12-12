//! Purga 3: widget fijo en el escritorio con RAM, memoria gráfica, CPU y el uso de tokens de tus
//! cuentas de IA (Claude Code, Codex, Antigravity). Clic en el sistema → panel de procesos.
//!
//! Argumentos:
//!   --panel             abre también el panel de procesos (lo usa «Ejecutar como administrador»)
//!   --captura <png>     pinta el widget en un PNG y sale (para revisar el aspecto)
#![windows_subsystem = "windows"]

mod eleven;
mod fondo;
mod formato;
mod inicio;
mod vista;
mod widget;

use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
use windows_sys::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Lo que comparten el widget, el panel y el hilo de tokens.
pub struct App {
    pub cfg: Arc<Mutex<tokens::Config>>,
    pub mon: Rc<RefCell<sistema::Monitor>>,
    pub fondo: fondo::Fondo,
    pub eleven: eleven::Vigia,
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

fn ruta_ini() -> PathBuf {
    std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("purga.ini"))).unwrap_or_else(|| PathBuf::from("purga.ini"))
}

/// Abre el panel de procesos (o lo trae al frente) con la posición y opciones guardadas.
pub fn abrir_panel() {
    let Some(app) = APP.with(|a| a.borrow().clone()) else { return };
    let ajustes = {
        let Ok(c) = app.cfg.lock() else { return };
        panel::Ajustes {
            x: c.panel_x,
            y: c.panel_y,
            ancho: c.panel_ancho,
            alto: c.panel_alto,
            intervalo_ms: c.intervalo_sistema,
            agrupar: c.agrupar_por_app,
        }
    };
    let cfg = app.cfg.clone();
    panel::abrir(
        app.mon.clone(),
        ajustes,
        Box::new(move |a: &panel::Ajustes| {
            if let Ok(mut c) = cfg.lock() {
                c.panel_x = a.x;
                c.panel_y = a.y;
                c.panel_ancho = a.ancho;
                c.panel_alto = a.alto;
                c.intervalo_sistema = a.intervalo_ms;
                c.agrupar_por_app = a.agrupar;
                let _ = c.guardar();
            }
        }),
    );
}

fn main() {
    // SAFETY: se llama antes de crear ninguna ventana.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let con_panel = args.iter().any(|a| a == "--panel");
    let captura = args.iter().position(|a| a == "--captura").and_then(|i| args.get(i + 1).cloned());

    dibujo::iniciar();
    let cfg = tokens::Config::cargar(&ruta_ini());

    if let Some(png) = captura {
        let mut mon = sistema::Monitor::nuevo();
        mon.refrescar();
        std::thread::sleep(std::time::Duration::from_millis(500));
        mon.refrescar();
        let mut copia = cfg.clone();
        let mut motor = tokens::Motor::nuevo(&copia, true, false);
        if args.iter().any(|a| a == "--demo") {
            // Cuentas inventadas: para capturas que se publican.
            motor.cargar_demo();
        } else {
            motor.escanear(&mut copia);
        }
        let v = vista::desde_motor(&motor.vista());
        let app = Rc::new(App {
            cfg: Arc::new(Mutex::new(cfg)),
            mon: Rc::new(RefCell::new(mon)),
            fondo: fondo::Fondo::sin_arrancar(),
            eleven: eleven::Vigia::sin_arrancar(),
        });
        if args.iter().any(|a| a == "--demo") {
            app.eleven.poner(Some(eleven::demo()));
        } else {
            app.eleven.leer_una_vez();
        }
        let ok = widget::captura(app, Some(v), &png, args.iter().any(|a| a == "--expandir"));
        std::process::exit(if ok { 0 } else { 1 });
    }

    // Una sola copia: si ya hay una abierta, se le pide que abra el panel.
    let nombre = dibujo::w("Local\\Purga3-unica");
    // SAFETY: nombre terminado en cero; el mutex vive hasta que acaba el proceso.
    let mutex = unsafe { CreateMutexW(null_mut(), 1, nombre.as_ptr()) };
    // SAFETY: lectura del último error justo tras la llamada.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        if con_panel {
            // Relanzado como administrador: se espera a que la copia anterior termine de cerrarse.
            // SAFETY: identificador devuelto por CreateMutexW.
            let r = unsafe { WaitForSingleObject(mutex, 8000) };
            if r != 0 && r != 0x80 {
                return;
            }
        } else {
            let clase = dibujo::w(widget::CLASE);
            // SAFETY: nombre de clase terminado en cero.
            let h = unsafe { FindWindowW(clase.as_ptr(), null_mut()) };
            if !h.is_null() {
                // SAFETY: ventana de la otra copia; solo se le envía un aviso.
                unsafe { PostMessageW(h, widget::WM_ABRIR_PANEL, 0, 0) };
            }
            return;
        }
    }

    let intervalo = cfg.intervalo_sistema;
    let mut mon = sistema::Monitor::nuevo();
    mon.refrescar();
    let app = Rc::new(App {
        cfg: Arc::new(Mutex::new(cfg)),
        mon: Rc::new(RefCell::new(mon)),
        fondo: fondo::Fondo::sin_arrancar(),
        eleven: eleven::Vigia::sin_arrancar(),
    });
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));

    widget::registrar_clase();
    let h = widget::crear(app.clone());
    app.fondo.arrancar(app.cfg.clone(), h);
    app.eleven.arrancar(h);
    widget::arrancar_temporizadores(h, intervalo);
    if con_panel {
        abrir_panel();
    }

    // SAFETY: bucle de mensajes estándar del hilo de la interfaz.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    app.fondo.parar();
}
