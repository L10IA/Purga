//! Lectura de tokens en un hilo aparte: el widget nunca se queda congelado mientras se leen los registros.

use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::vista::{self, Tipo, Vista};
use crate::widget::WM_VISTA;

enum Orden {
    Ya,
    Rapido(Duration),
    Parar,
}

pub struct Fondo {
    tx: Mutex<Option<Sender<Orden>>>,
    lista: Arc<Mutex<Option<Vista>>>,
    progreso: Arc<Mutex<Option<tokens::Progreso>>>,
}

impl Fondo {
    pub fn sin_arrancar() -> Self {
        Self { tx: Mutex::new(None), lista: Arc::new(Mutex::new(None)), progreso: Arc::new(Mutex::new(None)) }
    }

    /// Arranca el hilo. Cada lectura termina avisando a la ventana con `WM_VISTA`.
    pub fn arrancar(&self, cfg: Arc<Mutex<tokens::Config>>, ventana: HWND) {
        let (tx, rx) = channel::<Orden>();
        let lista = self.lista.clone();
        let progreso = self.progreso.clone();
        let hw = ventana as isize;
        std::thread::spawn(move || {
            let mut motor = {
                let c = match cfg.lock() {
                    Ok(c) => c.clone(),
                    Err(_) => return,
                };
                tokens::Motor::nuevo(&c, true, true)
            };
            if let Ok(mut p) = progreso.lock() {
                *p = Some(motor.progreso());
            }
            let mut rapido_hasta: Option<Instant> = None;
            let mut espera = Duration::from_millis(300);
            loop {
                match rx.recv_timeout(espera) {
                    Ok(Orden::Parar) | Err(RecvTimeoutError::Disconnected) => return,
                    Ok(Orden::Rapido(d)) => rapido_hasta = Some(Instant::now() + d),
                    Ok(Orden::Ya) | Err(RecvTimeoutError::Timeout) => {}
                }
                // Varias órdenes seguidas se resuelven con una sola lectura.
                while let Ok(o) = rx.try_recv() {
                    match o {
                        Orden::Parar => return,
                        Orden::Rapido(d) => rapido_hasta = Some(Instant::now() + d),
                        Orden::Ya => {}
                    }
                }
                let mut copia = match cfg.lock() {
                    Ok(c) => c.clone(),
                    Err(_) => return,
                };
                let cambio_cuentas = motor.escanear(&mut copia);
                let segundos = copia.segundos_refresco.clamp(5, 3600) as u64;
                if cambio_cuentas {
                    if let Ok(mut c) = cfg.lock() {
                        c.cuentas = copia.cuentas.clone();
                        let _ = c.guardar();
                    }
                }
                if let Ok(mut l) = lista.lock() {
                    *l = Some(vista::desde_motor(&motor.vista()));
                }
                // SAFETY: si la ventana ya no existe, el mensaje se pierde sin más.
                unsafe { PostMessageW(hw as HWND, WM_VISTA, 0, 0) };
                espera = match rapido_hasta {
                    Some(t) if Instant::now() < t => Duration::from_millis(3000),
                    _ => {
                        rapido_hasta = None;
                        Duration::from_secs(segundos)
                    }
                };
            }
        });
        if let Ok(mut t) = self.tx.lock() {
            *t = Some(tx);
        }
    }

    fn enviar(&self, o: Orden) {
        if let Ok(t) = self.tx.lock() {
            if let Some(t) = t.as_ref() {
                let _ = t.send(o);
            }
        }
    }

    pub fn leer_ya(&self) {
        self.enviar(Orden::Ya)
    }
    /// Tras pulsar «Iniciar sesión», se lee cada 3 s durante un rato.
    pub fn rapido(&self, d: Duration) {
        self.enviar(Orden::Rapido(d));
        self.enviar(Orden::Ya);
    }
    pub fn parar(&self) {
        self.enviar(Orden::Parar)
    }
    /// «Claude Code 42%» mientras se lee; None si no.
    pub fn progreso(&self) -> Option<String> {
        self.progreso.lock().ok().and_then(|p| p.as_ref().and_then(|p| p.leer()))
    }
    pub fn tomar_vista(&self) -> Option<Vista> {
        self.lista.lock().ok().and_then(|mut l| l.take())
    }
}

/// Función que espera a que termine el inicio de sesión y devuelve su código de salida.
pub type Espera = Box<dyn FnOnce() -> i32 + Send>;

/// Abre el inicio de sesión de una cuenta (o de una cuenta nueva si `correo` es None).
pub fn lanzar_login(cfg: &Arc<Mutex<tokens::Config>>, tipo: Tipo, correo: Option<&str>) -> Result<Option<Espera>, String> {
    let c = cfg.lock().map_err(|_| "Configuración bloqueada".to_string())?.clone();
    let t = match tipo {
        Tipo::Claude => tokens::Tipo::Claude,
        Tipo::Codex => tokens::Tipo::Codex,
        Tipo::Antigravity => tokens::Tipo::Antigravity,
    };
    let mut hijo = tokens::iniciar_sesion(t, correo.unwrap_or(""), &c)?;
    if tipo == Tipo::Antigravity {
        return Ok(None);
    }
    Ok(Some(Box::new(move || hijo.wait().ok().and_then(|s| s.code()).unwrap_or(-1))))
}
