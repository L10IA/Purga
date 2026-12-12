//! ElevenLabs: créditos usados en el periodo del plan.
//!
//! A diferencia del resto de herramientas, ElevenLabs no guarda nada en el equipo, así que se le
//! pregunta a su API (`GET https://api.elevenlabs.io/v1/user/subscription`) con una clave que pega el
//! usuario. Es la única conexión de red de Purga y solo existe si hay clave guardada.
//! - La clave vive en el Administrador de credenciales de Windows (cifrada por usuario), no en el .ini.
//! - Solo se envía a `api.elevenlabs.io`, por HTTPS con la validación de certificados de Windows.
//! - De la respuesta se guardan plan, créditos usados, límite y fecha de reinicio.

use std::ptr::null_mut;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokens::json::Json;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::Win32::Security::Credentials::*;
use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard};
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::formato::ahora_unix;
use crate::widget::WM_ELEVEN;

const HOST: &str = "api.elevenlabs.io";
const RUTA: &str = "/v1/user/subscription";
const DESTINO: &str = "Purga/ElevenLabs";
const CADA: Duration = Duration::from_secs(15 * 60);
const REINTENTO: Duration = Duration::from_secs(2 * 60);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Datos {
    /// Plan («creator», «pro»…).
    pub plan: String,
    /// Créditos usados en el periodo.
    pub usados: i64,
    /// Créditos del periodo.
    pub limite: i64,
    /// Segundos Unix del próximo reinicio (0 si no se sabe).
    pub reinicio: i64,
    /// Periodo de los créditos: «mes», «3 meses», «6 meses» o «año».
    pub periodo: String,
}

impl Datos {
    pub fn pct(&self) -> f64 {
        if self.limite > 0 { 100.0 * self.usados as f64 / self.limite as f64 } else { 0.0 }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Estado {
    /// Lo último que se leyó bien (se conserva si una lectura posterior falla).
    pub datos: Option<Datos>,
    /// Por qué falló la última lectura.
    pub error: Option<String>,
    /// Segundos Unix de la última lectura buena.
    pub leido: i64,
}

/// Lee la respuesta de `/v1/user/subscription`.
pub fn de_json(b: &[u8]) -> Option<Datos> {
    let j = Json::nuevo(b);
    let k = j.claves(
        Some(j.ws(0)),
        [b"tier", b"character_count", b"character_limit", b"next_character_count_reset_unix", b"character_refresh_period"],
    );
    k[1]?;
    k[2]?;
    let periodo = match j.texto(k[4]).as_deref() {
        Some("3_month_period") => "3 meses",
        Some("6_month_period") => "6 meses",
        Some("annual_period") => "año",
        _ => "mes",
    };
    Some(Datos {
        plan: j.texto(k[0]).unwrap_or_default(),
        usados: j.entero(k[1]),
        limite: j.entero(k[2]),
        reinicio: j.entero(k[3]),
        periodo: periodo.to_string(),
    })
}

/// Una clave de API de ElevenLabs: letras, cifras, `_` y `-`, de 20 a 200 caracteres.
pub fn clave_valida(s: &str) -> bool {
    (20..=200).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

#[derive(Debug, PartialEq)]
pub enum Fallo {
    Clave,
    Permiso,
    Http(u32),
    Respuesta,
    Red,
}

impl Fallo {
    pub fn texto(&self) -> String {
        match self {
            Fallo::Clave => "clave no válida".into(),
            Fallo::Permiso => "la clave no puede leer el usuario".into(),
            Fallo::Http(c) => format!("error {c} del servidor"),
            Fallo::Respuesta => "respuesta inesperada".into(),
            Fallo::Red => "sin conexión".into(),
        }
    }
}

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Asa de WinHTTP que se cierra sola.
struct Asa(*mut core::ffi::c_void);
impl Drop for Asa {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: asa abierta por WinHTTP y cerrada una sola vez.
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

/// Pide la suscripción a la API: (código HTTP, cuerpo). Síncrono: se llama desde el hilo de ElevenLabs.
fn consultar(clave: &str) -> Result<(u32, Vec<u8>), Fallo> {
    let agente = w("Purga/3");
    let host = w(HOST);
    let verbo = w("GET");
    let ruta = w(RUTA);
    let cab = w(&format!("xi-api-key: {clave}\r\nAccept: application/json\r\n"));
    // SAFETY: cadenas terminadas en cero que viven toda la función; las asas se cierran con `Asa`.
    unsafe {
        let s = Asa(WinHttpOpen(agente.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null_mut(), null_mut(), 0));
        if s.0.is_null() {
            return Err(Fallo::Red);
        }
        WinHttpSetTimeouts(s.0, 10_000, 10_000, 10_000, 15_000);
        let c = Asa(WinHttpConnect(s.0, host.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0));
        if c.0.is_null() {
            return Err(Fallo::Red);
        }
        let r = Asa(WinHttpOpenRequest(c.0, verbo.as_ptr(), ruta.as_ptr(), null_mut(), null_mut(), null_mut(), WINHTTP_FLAG_SECURE));
        if r.0.is_null() {
            return Err(Fallo::Red);
        }
        if WinHttpSendRequest(r.0, cab.as_ptr(), u32::MAX, null_mut(), 0, 0, 0) == 0 || WinHttpReceiveResponse(r.0, null_mut()) == 0 {
            return Err(Fallo::Red);
        }
        let mut codigo: u32 = 0;
        let mut tam = 4u32;
        let ok = WinHttpQueryHeaders(
            r.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null_mut(),
            (&mut codigo as *mut u32).cast(),
            &mut tam,
            null_mut(),
        );
        if ok == 0 {
            return Err(Fallo::Red);
        }
        let mut cuerpo = Vec::new();
        loop {
            let mut hay = 0u32;
            if WinHttpQueryDataAvailable(r.0, &mut hay) == 0 {
                return Err(Fallo::Red);
            }
            if hay == 0 {
                break;
            }
            let ini = cuerpo.len();
            cuerpo.resize(ini + hay as usize, 0);
            let mut leidos = 0u32;
            if WinHttpReadData(r.0, cuerpo[ini..].as_mut_ptr().cast(), hay, &mut leidos) == 0 {
                return Err(Fallo::Red);
            }
            cuerpo.truncate(ini + leidos as usize);
            if cuerpo.len() > 1 << 20 {
                return Err(Fallo::Respuesta);
            }
        }
        Ok((codigo, cuerpo))
    }
}

/// Convierte la respuesta en datos o en el motivo del fallo. ElevenLabs contesta 400 o 401 con
/// `invalid_api_key` a una clave mala, y `missing_permissions` si a la clave le falta «leer usuario».
fn interpretar(codigo: u32, cuerpo: &[u8]) -> Result<Datos, Fallo> {
    let dice = |t: &[u8]| cuerpo.windows(t.len()).any(|v| v == t);
    match codigo {
        200 => de_json(cuerpo).ok_or(Fallo::Respuesta),
        _ if dice(b"missing_permissions") => Err(Fallo::Permiso),
        401 => Err(Fallo::Clave),
        _ if dice(b"invalid_api_key") => Err(Fallo::Clave),
        403 => Err(Fallo::Permiso),
        c => Err(Fallo::Http(c)),
    }
}

/// Lee la suscripción con `clave`.
pub fn leer(clave: &str) -> Result<Datos, Fallo> {
    let (codigo, cuerpo) = consultar(clave)?;
    interpretar(codigo, &cuerpo)
}

// ------------------------------------------------------------ clave

/// La clave guardada en el Administrador de credenciales, si hay.
pub fn leer_clave() -> Option<String> {
    leer_clave_en(DESTINO)
}

fn leer_clave_en(nombre: &str) -> Option<String> {
    let destino = w(nombre);
    let mut c: *mut CREDENTIALW = null_mut();
    // SAFETY: la credencial la reserva Windows y se libera con CredFree tras copiarla.
    unsafe {
        if CredReadW(destino.as_ptr(), CRED_TYPE_GENERIC, 0, &mut c) == 0 || c.is_null() {
            return None;
        }
        let blob = std::slice::from_raw_parts((*c).CredentialBlob, (*c).CredentialBlobSize as usize).to_vec();
        CredFree(c.cast());
        String::from_utf8(blob).ok().filter(|k| clave_valida(k))
    }
}

pub fn guardar_clave(clave: &str) -> bool {
    guardar_clave_en(DESTINO, clave)
}

fn guardar_clave_en(nombre: &str, clave: &str) -> bool {
    if !clave_valida(clave) {
        return false;
    }
    let mut destino = w(nombre);
    let mut usuario = w("api");
    let mut blob = clave.as_bytes().to_vec();
    // SAFETY: estructura completa con punteros a búferes que viven hasta que vuelve CredWriteW.
    unsafe {
        let mut c: CREDENTIALW = std::mem::zeroed();
        c.Type = CRED_TYPE_GENERIC;
        c.TargetName = destino.as_mut_ptr();
        c.UserName = usuario.as_mut_ptr();
        c.CredentialBlobSize = blob.len() as u32;
        c.CredentialBlob = blob.as_mut_ptr();
        c.Persist = CRED_PERSIST_LOCAL_MACHINE;
        CredWriteW(&c, 0) != 0
    }
}

pub fn borrar_clave() -> bool {
    borrar_clave_en(DESTINO)
}

fn borrar_clave_en(nombre: &str) -> bool {
    let destino = w(nombre);
    // SAFETY: nombre terminado en cero.
    unsafe { CredDeleteW(destino.as_ptr(), CRED_TYPE_GENERIC, 0) != 0 }
}

/// Texto del portapapeles, si hay.
pub fn texto_portapapeles(h: HWND) -> Option<String> {
    // SAFETY: el portapapeles se abre y se cierra aquí; el texto se copia antes de soltarlo.
    unsafe {
        if OpenClipboard(h) == 0 {
            return None;
        }
        let mut res = None;
        let mem = GetClipboardData(13); // CF_UNICODETEXT
        if !mem.is_null() {
            let p = GlobalLock(mem) as *const u16;
            if !p.is_null() {
                let mut n = 0usize;
                while n < 4096 && *p.add(n) != 0 {
                    n += 1;
                }
                res = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                GlobalUnlock(mem);
            }
        }
        CloseClipboard();
        res
    }
}

/// Vacía el portapapeles (para no dejar la clave ahí tras guardarla).
pub fn vaciar_portapapeles(h: HWND) {
    // SAFETY: abrir, vaciar y cerrar.
    unsafe {
        if OpenClipboard(h) != 0 {
            EmptyClipboard();
            CloseClipboard();
        }
    }
}

// ------------------------------------------------------------ hilo

/// Consulta ElevenLabs en un hilo aparte cada 15 minutos (o cuando se le pide) y avisa al widget.
pub struct Vigia {
    tx: Mutex<Option<Sender<()>>>,
    estado: Arc<Mutex<Option<Estado>>>,
}

impl Vigia {
    pub fn sin_arrancar() -> Self {
        Self { tx: Mutex::new(None), estado: Arc::new(Mutex::new(None)) }
    }

    pub fn arrancar(&self, ventana: HWND) {
        let (tx, rx) = channel::<()>();
        let estado = self.estado.clone();
        let hw = ventana as isize;
        std::thread::spawn(move || loop {
            let espera = match leer_clave() {
                None => {
                    if let Ok(mut e) = estado.lock() {
                        *e = None;
                    }
                    CADA
                }
                Some(clave) => {
                    let r = leer(&clave);
                    let red = r == Err(Fallo::Red);
                    if let Ok(mut e) = estado.lock() {
                        let mut nuevo = e.take().unwrap_or_default();
                        match r {
                            Ok(d) => {
                                nuevo.datos = Some(d);
                                nuevo.error = None;
                                nuevo.leido = ahora_unix();
                            }
                            Err(f) => nuevo.error = Some(f.texto()),
                        }
                        *e = Some(nuevo);
                    }
                    if red { REINTENTO } else { CADA }
                }
            };
            // SAFETY: si la ventana ya no existe, el mensaje se pierde sin más.
            unsafe { PostMessageW(hw as HWND, WM_ELEVEN, 0, 0) };
            match rx.recv_timeout(espera) {
                Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while rx.try_recv().is_ok() {}
        });
        if let Ok(mut t) = self.tx.lock() {
            *t = Some(tx);
        }
    }

    pub fn leer_ya(&self) {
        if let Ok(t) = self.tx.lock() {
            if let Some(t) = t.as_ref() {
                let _ = t.send(());
            }
        }
    }

    /// Para capturas: lee una vez en este hilo (si hay clave) sin arrancar nada.
    pub fn leer_una_vez(&self) {
        if let Some(clave) = leer_clave() {
            let e = match leer(&clave) {
                Ok(d) => Estado { datos: Some(d), error: None, leido: ahora_unix() },
                Err(f) => Estado { datos: None, error: Some(f.texto()), leido: 0 },
            };
            self.poner(Some(e));
        }
    }

    pub fn poner(&self, e: Option<Estado>) {
        if let Ok(mut s) = self.estado.lock() {
            *s = e;
        }
    }

    pub fn estado(&self) -> Option<Estado> {
        self.estado.lock().ok().and_then(|e| e.clone())
    }
}

/// Datos inventados, para capturas que se publican.
pub fn demo() -> Estado {
    let ahora = ahora_unix();
    Estado {
        datos: Some(Datos { plan: "creator".into(), usados: 61_400, limite: 121_000, reinicio: ahora + 12 * 86_400, periodo: "mes".into() }),
        error: None,
        leido: ahora - 300,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn lee_la_suscripcion() {
        let j = br#"{"tier":"creator","character_count":61400,"character_limit":121000,"max_character_limit_extension":null,
            "voice_slots_used":1,"open_invoices":[{"amount_due_cents":1000}],"next_character_count_reset_unix":1738356858,
            "character_refresh_period":"monthly_period","current_overage":{"amount":"0","currency":"usd"}}"#;
        let d = de_json(j).expect("datos");
        assert_eq!(d, Datos { plan: "creator".into(), usados: 61_400, limite: 121_000, reinicio: 1_738_356_858, periodo: "mes".into() });
        assert!((d.pct() - 50.743).abs() < 0.01);
        let anual = br#"{"tier":"pro","character_count":0,"character_limit":500000,"next_character_count_reset_unix":null,"character_refresh_period":"annual_period"}"#;
        let d = de_json(anual).expect("datos");
        assert_eq!((d.reinicio, d.periodo.as_str()), (0, "año"));
        assert_eq!(de_json(br#"{"detail":{"status":"invalid_api_key"}}"#), None);
    }

    /// Toca el Administrador de credenciales (con un nombre de prueba): `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn clave_ida_y_vuelta() {
        let nombre = "Purga/ElevenLabs-prueba";
        let clave = format!("prueba_{}", "c".repeat(30));
        let _ = borrar_clave_en(nombre);
        assert_eq!(leer_clave_en(nombre), None);
        assert!(guardar_clave_en(nombre, &clave));
        assert_eq!(leer_clave_en(nombre).as_deref(), Some(clave.as_str()));
        assert!(borrar_clave_en(nombre));
        assert_eq!(leer_clave_en(nombre), None);
        assert!(!guardar_clave_en(nombre, "no vale"));
    }

    /// Sale a internet con una clave inventada: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn api_rechaza_clave_inventada() {
        let clave = format!("sk_{}", "0".repeat(48));
        assert_eq!(leer(&clave), Err(Fallo::Clave));
    }

    #[test]
    fn interpreta_los_fallos() {
        let mala = br#"{"detail":{"type":"authentication_error","code":"invalid_api_key","message":"API key is invalid.","status":"invalid_api_key"}}"#;
        assert_eq!(interpretar(400, mala), Err(Fallo::Clave));
        assert_eq!(interpretar(401, b"{}"), Err(Fallo::Clave));
        let sin_permiso = br#"{"detail":{"status":"missing_permissions","message":"The API key you used is missing the permission user_read"}}"#;
        assert_eq!(interpretar(401, sin_permiso), Err(Fallo::Permiso));
        assert_eq!(interpretar(500, b"oops"), Err(Fallo::Http(500)));
        assert_eq!(interpretar(200, b"<html>"), Err(Fallo::Respuesta));
        assert_eq!(interpretar(200, br#"{"character_count":1,"character_limit":2}"#).map(|d| d.limite), Ok(2));
    }

    #[test]
    fn valida_la_clave() {
        // Claves armadas al vuelo: así no hay en el código nada con forma de clave real.
        assert!(clave_valida(&format!("sk_{}", "a".repeat(48))));
        assert!(clave_valida(&"b".repeat(32)));
        assert!(!clave_valida("corta"));
        assert!(!clave_valida(&format!("sk_{} {}", "a".repeat(20), "a".repeat(20))));
        assert!(!clave_valida("Hola, esto es un texto copiado cualquiera del navegador"));
    }
}
