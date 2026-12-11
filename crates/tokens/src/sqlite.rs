//! Lectura de bases SQLite con winsqlite3.dll, que ya viene con Windows (así el programa no pesa).
//! La DLL se carga solo desde System32.
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::sync::OnceLock;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

type P = *mut c_void;
struct Api {
    open_v2: unsafe extern "system" fn(*const c_char, *mut P, c_int, *const c_char) -> c_int,
    close: unsafe extern "system" fn(P) -> c_int,
    busy_timeout: unsafe extern "system" fn(P, c_int) -> c_int,
    prepare_v2: unsafe extern "system" fn(P, *const c_char, c_int, *mut P, *mut *const c_char) -> c_int,
    bind_int64: unsafe extern "system" fn(P, c_int, i64) -> c_int,
    step: unsafe extern "system" fn(P) -> c_int,
    finalize: unsafe extern "system" fn(P) -> c_int,
    column_count: unsafe extern "system" fn(P) -> c_int,
    column_text: unsafe extern "system" fn(P, c_int) -> *const c_char,
    column_int64: unsafe extern "system" fn(P, c_int) -> i64,
    column_blob: unsafe extern "system" fn(P, c_int) -> *const c_void,
    column_bytes: unsafe extern "system" fn(P, c_int) -> c_int,
    errmsg: unsafe extern "system" fn(P) -> *const c_char,
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        let nombre: Vec<u16> = "winsqlite3.dll\0".encode_utf16().collect();
        // SAFETY: nombre terminado en cero; solo se busca en System32.
        let h = unsafe { LoadLibraryExW(nombre.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if h.is_null() {
            return None;
        }
        macro_rules! f {
            // SAFETY: las firmas son las de la API pública y estable de SQLite; en x64 «system» y «C»
            // son la misma convención de llamada.
            ($n:literal) => {
                unsafe { std::mem::transmute(GetProcAddress(h, $n.as_ptr().cast())?) }
            };
        }
        Some(Api {
            open_v2: f!(c"sqlite3_open_v2"),
            close: f!(c"sqlite3_close"),
            busy_timeout: f!(c"sqlite3_busy_timeout"),
            prepare_v2: f!(c"sqlite3_prepare_v2"),
            bind_int64: f!(c"sqlite3_bind_int64"),
            step: f!(c"sqlite3_step"),
            finalize: f!(c"sqlite3_finalize"),
            column_count: f!(c"sqlite3_column_count"),
            column_text: f!(c"sqlite3_column_text"),
            column_int64: f!(c"sqlite3_column_int64"),
            column_blob: f!(c"sqlite3_column_blob"),
            column_bytes: f!(c"sqlite3_column_bytes"),
            errmsg: f!(c"sqlite3_errmsg"),
        })
    })
    .as_ref()
}

/// Fila de texto de [`consultar`].
pub type Fila = Vec<Option<String>>;

const SOLO_LECTURA: c_int = 1;
const LEER_Y_CREAR: c_int = 2 | 4;
const FILA: c_int = 100;
const HECHO: c_int = 101;
/// Los blobs mayores se pasan vacíos.
const MAX_BLOB: usize = 16 << 20;

struct Conexion(P, &'static Api);
impl Drop for Conexion {
    fn drop(&mut self) {
        // SAFETY: el puntero lo devolvió sqlite3_open_v2 (o es nulo, que sqlite3_close acepta) y solo
        // se cierra aquí.
        unsafe { (self.1.close)(self.0) };
    }
}
struct Consulta(P, &'static Api);
impl Drop for Consulta {
    fn drop(&mut self) {
        // SAFETY: el puntero lo devolvió sqlite3_prepare_v2 y solo se libera aquí.
        unsafe { (self.1.finalize)(self.0) };
    }
}

/// Ejecuta una consulta de solo lectura y devuelve las columnas como texto.
pub fn consultar(base: &Path, sql: &str) -> Result<Vec<Fila>, String> {
    abrir_y_consultar(base, sql, SOLO_LECTURA)
}

/// Solo para preparar bases en las pruebas.
pub fn preparar(base: &Path, sentencias: &[&str]) -> Result<(), String> {
    sentencias.iter().try_for_each(|s| abrir_y_consultar(base, s, LEER_Y_CREAR).map(|_| ()))
}

fn abrir_y_consultar(base: &Path, sql: &str, modo: c_int) -> Result<Vec<Fila>, String> {
    let a = api().ok_or("falta winsqlite3.dll")?;
    let ruta = CString::new(base.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
    let sql = CString::new(sql).map_err(|e| e.to_string())?;
    // SAFETY: cadenas terminadas en cero que viven toda la llamada; los textos devueltos se copian
    // antes del siguiente paso; Conexion y Consulta se liberan en orden inverso al de creación.
    unsafe {
        let mut db = std::ptr::null_mut();
        let rc = (a.open_v2)(ruta.as_ptr(), &mut db, modo, std::ptr::null());
        let con = Conexion(db, a);
        let error = || {
            if db.is_null() {
                return "sin memoria".to_string();
            }
            CStr::from_ptr((a.errmsg)(db)).to_string_lossy().into_owned()
        };
        if rc != 0 {
            return Err(error());
        }
        (a.busy_timeout)(con.0, 2000);
        let mut st = std::ptr::null_mut();
        if (a.prepare_v2)(con.0, sql.as_ptr(), -1, &mut st, std::ptr::null_mut()) != 0 {
            return Err(error());
        }
        let q = Consulta(st, a);
        let n = (a.column_count)(q.0);
        let mut filas = vec![];
        loop {
            match (a.step)(q.0) {
                FILA => filas.push(
                    (0..n)
                        .map(|i| {
                            let p = (a.column_text)(q.0, i);
                            (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
                        })
                        .collect(),
                ),
                HECHO => return Ok(filas),
                _ => return Err(error()),
            }
        }
    }
}

/// Base abierta en solo lectura, para recorrer columnas binarias sin copiarlas.
pub struct Base {
    con: Conexion,
}

impl Base {
    /// Abre la base en solo lectura (espera hasta 2 s si está bloqueada). `None` si no se puede.
    pub fn abrir_solo_lectura(ruta: &Path) -> Option<Base> {
        let a = api()?;
        let ruta = CString::new(ruta.to_string_lossy().as_bytes()).ok()?;
        let mut db = std::ptr::null_mut();
        // SAFETY: ruta terminada en cero que vive toda la llamada; `db` recibe el puntero.
        let rc = unsafe { (a.open_v2)(ruta.as_ptr(), &mut db, SOLO_LECTURA, std::ptr::null()) };
        let con = Conexion(db, a);
        if rc != 0 || db.is_null() {
            return None;
        }
        // SAFETY: conexión recién abierta y válida.
        unsafe { (a.busy_timeout)(con.0, 2000) };
        Some(Base { con })
    }

    /// Ejecuta `sql` y llama a `fila(idx, blob)` por cada fila. Columnas: `(idx INTEGER, blob)` o, con
    /// `solo_blob`, `(blob)` (idx = 0). Si el texto lleva `?1`, se le enlaza `arg`. Los blobs nulos,
    /// vacíos o mayores de 16 MB llegan vacíos. Si `fila` devuelve `false` se para.
    /// Devuelve `true` solo si se recorrieron todas las filas sin error.
    pub fn consultar_blobs(&self, sql: &str, arg: i64, solo_blob: bool, mut fila: impl FnMut(i64, &[u8]) -> bool) -> bool {
        let a = self.con.1;
        let Ok(q) = CString::new(sql) else { return false };
        let mut st = std::ptr::null_mut();
        // SAFETY: conexión válida; texto terminado en cero que vive toda la llamada.
        if unsafe { (a.prepare_v2)(self.con.0, q.as_ptr(), -1, &mut st, std::ptr::null_mut()) } != 0 || st.is_null() {
            return false;
        }
        let c = Consulta(st, a);
        if sql.contains("?1") {
            // SAFETY: sentencia válida con al menos un parámetro.
            unsafe { (a.bind_int64)(c.0, 1, arg) };
        }
        let col = if solo_blob { 0 } else { 1 };
        loop {
            // SAFETY: sentencia válida.
            let rc = unsafe { (a.step)(c.0) };
            if rc != FILA {
                return rc == HECHO;
            }
            // SAFETY: hay fila actual. El puntero del blob vale hasta el siguiente paso de esta sentencia;
            // el trozo solo se presta a `fila` durante la llamada y no puede guardarse.
            let (idx, datos) = unsafe {
                let idx = if solo_blob { 0 } else { (a.column_int64)(c.0, 0) };
                let p = (a.column_blob)(c.0, col);
                let largo = (a.column_bytes)(c.0, col);
                let datos: &[u8] = if p.is_null() || largo <= 0 || largo as usize > MAX_BLOB {
                    &[]
                } else {
                    std::slice::from_raw_parts(p.cast::<u8>(), largo as usize)
                };
                (idx, datos)
            };
            if !fila(idx, datos) {
                return false;
            }
        }
    }
}
