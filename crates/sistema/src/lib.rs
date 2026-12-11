//! Lectura del sistema para Purga: RAM, CPU, memoria gráfica y procesos, y cierre de procesos.
//!
//! Toma una «foto» de todos los procesos con una sola llamada a `NtQuerySystemInformation`
//! (en vez de abrir cada proceso) y lee la GPU con contadores PDH. Los búferes se reutilizan
//! entre refrescos para que llamarlo cada 1–5 s cueste muy poco.
//!
//! ```ignore
//! let mut m = sistema::Monitor::nuevo();
//! m.refrescar();               // la CPU y el uso de GPU salen en 0 hasta el segundo refresco
//! let r = m.resumen();
//! println!("{} de {}", r.ram_usada, r.ram_total);
//! ```
//!
//! Solo para Windows de 64 bits (las estructuras nativas se leen con sus desplazamientos x64).

mod dxgi;
pub mod filas;
pub mod formato;
mod gpu;

use std::collections::{HashMap, HashSet, VecDeque};
use std::ptr::null_mut;
use std::time::Instant;

use windows_sys::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, FILETIME, HANDLE};
use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{
    GetActiveProcessorCount, GetCurrentProcess, GetCurrentProcessId, GetProcessTimes, GetSystemTimes, OpenProcess,
    OpenProcessToken, QueryFullProcessImageNameW, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};

const _SOLO_64_BITS: () = assert!(size_of::<usize>() == 8, "sistema solo admite Windows de 64 bits");

const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
const STATUS_BUFFER_TOO_SMALL: i32 = 0xC000_0023_u32 as i32;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_PARAMETER: u32 = 87;

/// Procesos que nunca se finalizan: tumbarlos cuelga o reinicia Windows.
const CRITICOS: &[&str] = &[
    "system", "registry", "secure system", "memory compression", "memcompression", "smss.exe", "csrss.exe", "wininit.exe",
    "winlogon.exe", "services.exe", "lsass.exe", "lsaiso.exe", "svchost.exe", "dwm.exe", "fontdrvhost.exe", "sihost.exe",
    "ntoskrnl.exe",
];

/// ¿Es un proceso crítico del sistema? (`clave` = nombre en minúsculas).
pub fn es_critico(clave: &str) -> bool {
    CRITICOS.contains(&clave)
}

/// Un proceso en la última foto.
#[derive(Clone, Debug, Default)]
pub struct Proceso {
    pub pid: u32,
    pub padre: u32,
    pub sesion: u32,
    /// Momento de creación (FILETIME, 100 ns). Junto con el PID identifica al proceso sin ambigüedad.
    pub creacion: i64,
    /// Conjunto de trabajo privado (lo que libera de verdad al cerrarlo): la columna «RAM».
    pub ram_privada: u64,
    /// Conjunto de trabajo total (incluye páginas compartidas, como «Memoria» de PowerShell `WS`).
    pub conjunto: u64,
    /// Memoria gráfica dedicada que usa (suma de todas las GPU).
    pub gpu_ded: u64,
    /// Memoria gráfica compartida que usa.
    pub gpu_comp: u64,
    /// % de CPU de todo el equipo (0–100).
    pub cpu: f32,
    /// % de uso del motor de GPU más ocupado (0–100).
    pub gpu_uso: f32,
    /// Nombre del ejecutable, p. ej. «chrome.exe».
    pub nombre: String,
    /// `nombre` en minúsculas (clave de agrupación).
    pub clave: String,
    /// Nombre para mostrar: la descripción del archivo si la tiene («Google Chrome»), si no el nombre sin «.exe».
    pub visible: String,
    /// `visible` en minúsculas (búsqueda y orden).
    pub visible_min: String,
    /// Nombre del ejecutable cuando `visible` es la descripción.
    pub secundario: Option<String>,
    pub ruta: Option<String>,
    /// Crítico, el propio Purga, o PID 0/4: nunca se finaliza.
    pub protegido: bool,
    linea: Option<String>,
    args: Option<String>,
    args_leidos: bool,
    tiempo_cpu: i64,
    gen: u32,
}

impl Proceso {
    /// Proceso de prueba (para las pruebas de agrupación y protección).
    pub fn de_prueba(pid: u32, padre: u32, nombre: &str, ram: u64) -> Self {
        let clave = nombre.to_lowercase();
        let visible = quitar_exe(nombre).to_string();
        Proceso {
            pid,
            padre,
            creacion: pid as i64 * 10,
            ram_privada: ram,
            conjunto: ram,
            protegido: pid == 0 || pid == 4 || es_critico(&clave),
            nombre: nombre.to_string(),
            visible_min: visible.to_lowercase(),
            visible,
            clave,
            ..Default::default()
        }
    }

    /// Línea de comandos completa, si ya se leyó con [`Monitor::args`].
    pub fn linea_comandos(&self) -> Option<&str> {
        self.linea.as_deref()
    }
}

/// Una tarjeta gráfica.
#[derive(Clone, Debug, Default)]
pub struct Adaptador {
    /// Nombre sin «(TM)» ni «(R)», p. ej. «NVIDIA GeForce RTX 4070».
    pub nombre: String,
    /// LUID del adaptador (alto << 32 | bajo).
    pub luid: u64,
    /// Memoria dedicada total (0 si no se sabe).
    pub total: u64,
    /// Memoria compartida máxima que puede usar (RAM del sistema).
    pub comp_total: u64,
    /// Memoria dedicada en uso.
    pub usada: u64,
    /// Memoria compartida en uso.
    pub compartida: u64,
    /// % del motor más ocupado de esta GPU.
    pub uso_pct: f32,
}

/// Lo que necesita el widget.
#[derive(Clone, Debug, Default)]
pub struct Resumen {
    pub ram_usada: u64,
    pub ram_total: u64,
    pub cpu_pct: f32,
    pub num_procesos: u32,
    pub gpus: Vec<GpuResumen>,
}

#[derive(Clone, Debug, Default)]
pub struct GpuResumen {
    pub nombre: String,
    pub ded_usada: u64,
    pub ded_total: u64,
    pub comp_usada: u64,
    pub comp_total: u64,
    pub uso_pct: f32,
}

/// Resultado de [`Monitor::finalizar`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resultado {
    pub finalizados: u32,
    /// Windows no dejó (hace falta ser administrador, o el proceso está protegido por el sistema).
    pub denegados: u32,
    /// Ya no existían (o su PID ahora es de otro proceso).
    pub desaparecidos: u32,
    /// Protegidos por Purga (críticos o el propio Purga): ni se intentó.
    pub protegidos: u32,
    /// RAM privada aproximada que se liberó.
    pub ram_liberada: u64,
    /// Memoria gráfica dedicada aproximada que se liberó.
    pub gpu_liberada: u64,
}

/// Foto del sistema, refrescada a mano con [`Monitor::refrescar`].
pub struct Monitor {
    procesos: HashMap<u32, Proceso>,
    adaptadores: Vec<Adaptador>,
    gpu: gpu::Muestreador,
    ram_total: u64,
    ram_usada: u64,
    cpu: f32,
    num_procesos: u32,
    pid_propio: u32,
    buf: Vec<u64>,
    gen: u32,
    ultimo_reloj: Option<Instant>,
    tiempos: Option<(u64, u64, u64)>,
    nucleos: u32,
    descripciones: HashMap<String, Option<String>>,
    buf_ruta: Vec<u16>,
    buf_cmd: Vec<u64>,
    hogar: String,
}

impl Default for Monitor {
    fn default() -> Self {
        Self::nuevo()
    }
}

impl Monitor {
    /// Prepara los búferes, lee las tarjetas gráficas (DXGI) y abre los contadores de GPU.
    /// No toma ninguna muestra: llama a [`refrescar`](Self::refrescar).
    pub fn nuevo() -> Self {
        // SAFETY: funciones sin parámetros. 0xFFFF = ALL_PROCESSOR_GROUPS.
        let (pid_propio, nucleos) = unsafe { (GetCurrentProcessId(), GetActiveProcessorCount(0xFFFF)) };
        let mut adaptadores = dxgi::adaptadores();
        adaptadores.sort_by(|a, b| b.total.cmp(&a.total));
        Monitor {
            procesos: HashMap::with_capacity(512),
            adaptadores,
            gpu: gpu::Muestreador::nuevo(),
            ram_total: 0,
            ram_usada: 0,
            cpu: 0.0,
            num_procesos: 0,
            pid_propio,
            buf: vec![0u64; (1 << 20) / 8],
            gen: 0,
            ultimo_reloj: None,
            tiempos: None,
            nucleos: nucleos.max(1),
            descripciones: HashMap::new(),
            buf_ruta: vec![0u16; 1024],
            buf_cmd: Vec::new(),
            hogar: std::env::var("USERPROFILE").unwrap_or_default(),
        }
    }

    /// Toma una muestra nueva de procesos, memoria, CPU y GPU.
    pub fn refrescar(&mut self) {
        self.muestrear_procesos();
        self.muestrear_memoria_y_cpu();
        self.gpu.muestrear();
        self.aplicar_gpu();
    }

    // ------------------------------------------------------------------ lectura

    pub fn resumen(&self) -> Resumen {
        Resumen {
            ram_usada: self.ram_usada,
            ram_total: self.ram_total,
            cpu_pct: self.cpu,
            num_procesos: self.num_procesos,
            gpus: self
                .adaptadores
                .iter()
                .map(|a| GpuResumen {
                    nombre: a.nombre.clone(),
                    ded_usada: a.usada,
                    ded_total: a.total,
                    comp_usada: a.compartida,
                    comp_total: a.comp_total,
                    uso_pct: a.uso_pct,
                })
                .collect(),
        }
    }

    pub fn ram_usada(&self) -> u64 {
        self.ram_usada
    }
    pub fn ram_total(&self) -> u64 {
        self.ram_total
    }
    /// % de CPU de todo el equipo.
    pub fn cpu_pct(&self) -> f32 {
        self.cpu
    }
    pub fn num_procesos(&self) -> u32 {
        self.num_procesos
    }
    /// PID de este programa.
    pub fn pid_propio(&self) -> u32 {
        self.pid_propio
    }
    /// RAM privada que usa este programa.
    pub fn ram_propia(&self) -> u64 {
        self.procesos.get(&self.pid_propio).map_or(0, |p| p.ram_privada)
    }
    /// Tarjetas gráficas, de más a menos memoria dedicada.
    pub fn adaptadores(&self) -> &[Adaptador] {
        &self.adaptadores
    }
    /// ¿Expone Windows la memoria gráfica por proceso?
    pub fn gpu_disponible(&self) -> bool {
        self.gpu.disponible
    }
    /// % de uso del motor de GPU más ocupado de todas las tarjetas.
    pub fn gpu_uso_total(&self) -> f32 {
        self.gpu.uso_total
    }
    pub fn procesos(&self) -> impl Iterator<Item = &Proceso> {
        self.procesos.values()
    }
    pub fn proceso(&self, pid: u32) -> Option<&Proceso> {
        self.procesos.get(&pid)
    }

    /// Resumen de la línea de comandos (lo que distingue instancias: «renderer», el script de node…).
    /// Se lee una sola vez por proceso y se guarda; `None` si no tiene argumentos o no se pudo leer.
    pub fn args(&mut self, pid: u32) -> Option<&str> {
        let p = self.procesos.get_mut(&pid)?;
        if !p.args_leidos {
            p.args_leidos = true;
            if pid > 4 {
                if let Some(l) = leer_linea(pid, &mut self.buf_cmd) {
                    p.args = formato::resumir_linea(&l, &self.hogar);
                    p.linea = Some(l);
                }
            }
        }
        p.args.as_deref()
    }

    /// Línea de comandos completa (la lee si hace falta).
    pub fn linea_comandos(&mut self, pid: u32) -> Option<&str> {
        self.args(pid);
        self.procesos.get(&pid)?.linea.as_deref()
    }

    // ------------------------------------------------------------------ finalizar

    /// Las raíces que se pueden finalizar y, si `arbol`, también todos sus descendientes.
    /// Nunca incluye procesos protegidos ni baja por debajo de explorer.exe (arrastraría todo el escritorio).
    pub fn resolver_objetivos(&self, raices: &[u32], arbol: bool) -> Vec<u32> {
        resolver(&self.procesos, raices, arbol)
    }

    /// Finaliza estos procesos. Salta los protegidos y los que ya no están en la foto, y comprueba
    /// que el PID siga siendo del mismo proceso (que no lo haya reutilizado otro).
    pub fn finalizar(&mut self, pids: &[u32]) -> Resultado {
        let mut r = Resultado::default();
        for &pid in pids {
            let Some(p) = self.procesos.get(&pid) else {
                r.desaparecidos += 1;
                continue;
            };
            if p.protegido || pid == self.pid_propio {
                r.protegidos += 1;
                continue;
            }
            // SAFETY: OpenProcess solo lee sus parámetros; el handle se cierra abajo.
            let mut h = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if h.is_null() {
                // SAFETY: igual que arriba.
                h = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
            }
            if h.is_null() {
                // SAFETY: sin parámetros.
                if unsafe { GetLastError() } == ERROR_INVALID_PARAMETER {
                    r.desaparecidos += 1;
                } else {
                    r.denegados += 1;
                }
                continue;
            }
            let reutilizado = creacion_de(h).is_some_and(|c| c != p.creacion);
            if reutilizado {
                r.desaparecidos += 1;
            } else {
                // SAFETY: handle válido con permiso de finalizar.
                if unsafe { TerminateProcess(h, 1) } != 0 {
                    r.finalizados += 1;
                    r.ram_liberada += p.ram_privada;
                    r.gpu_liberada += p.gpu_ded;
                } else if {
                    // SAFETY: solo lee el último error de este hilo.
                    unsafe { GetLastError() }
                } == ERROR_ACCESS_DENIED
                {
                    r.denegados += 1;
                } else {
                    r.desaparecidos += 1;
                }
            }
            // SAFETY: handle abierto arriba.
            unsafe { CloseHandle(h) };
        }
        r
    }

    // ------------------------------------------------------------------ muestreo

    fn muestrear_procesos(&mut self) {
        let mut ret = 0u32;
        let estado = loop {
            let tam = (self.buf.len() * 8) as u32;
            // SAFETY: búfer propio con su tamaño en bytes.
            let st = unsafe { NtQuerySystemInformation(SystemProcessInformation, self.buf.as_mut_ptr().cast(), tam, &mut ret) };
            if st == STATUS_INFO_LENGTH_MISMATCH && self.buf.len() * 8 < (256 << 20) {
                let nuevo = ((ret as usize + (1 << 16)).max(self.buf.len() * 16)).div_ceil(8);
                self.buf = vec![0u64; nuevo];
                continue;
            }
            break st;
        };
        if estado != 0 {
            return;
        }

        let ahora = Instant::now();
        let reloj = self.ultimo_reloj.map_or(0.0, |t| ahora.duration_since(t).as_nanos() as f64 / 100.0);
        self.ultimo_reloj = Some(ahora);
        self.gen = self.gen.wrapping_add(1);
        let gen = self.gen;
        let base = self.buf.as_ptr() as usize;
        let total = (ret as usize).min(self.buf.len() * 8);
        // SAFETY: vista de bytes del mismo búfer, sin escribir en él mientras se usa.
        let b: &[u8] = unsafe { std::slice::from_raw_parts(self.buf.as_ptr().cast(), total) };
        let mut desp = 0usize;
        let mut cuenta = 0u32;

        // SYSTEM_PROCESS_INFORMATION (x64): siguiente 0, privado 8, creación 32, usuario 40, núcleo 48,
        // nombre 56 (largo u16) y 64 (puntero), pid 80, padre 88, sesión 100, conjunto de trabajo 144.
        while desp + 152 <= b.len() {
            let siguiente = leer::<u32>(b, desp) as usize;
            let pid = leer::<u64>(b, desp + 80) as u32;
            let creacion = leer::<i64>(b, desp + 32);

            let fresco = !matches!(self.procesos.get(&pid), Some(p) if p.creacion == creacion);
            if fresco {
                let largo = leer::<u16>(b, desp + 56) as usize;
                let ptr = leer::<u64>(b, desp + 64) as usize;
                let nombre = if pid == 0 {
                    "Idle".to_string()
                } else {
                    cadena_en(b, base, ptr, largo).unwrap_or_else(|| "System".to_string())
                };
                let p = self.nuevo_proceso(pid, creacion, nombre);
                self.procesos.insert(pid, p);
            }
            if let Some(p) = self.procesos.get_mut(&pid) {
                let cpu = leer::<i64>(b, desp + 40) + leer::<i64>(b, desp + 48);
                p.cpu = if !fresco && reloj > 0.0 {
                    ((cpu - p.tiempo_cpu) as f64 * 100.0 / reloj / self.nucleos as f64).clamp(0.0, 100.0) as f32
                } else {
                    0.0
                };
                p.tiempo_cpu = cpu;
                p.padre = leer::<u64>(b, desp + 88) as u32;
                p.sesion = leer::<u32>(b, desp + 100);
                p.ram_privada = leer::<i64>(b, desp + 8).max(0) as u64;
                p.conjunto = leer::<u64>(b, desp + 144);
                p.gen = gen;
            }
            cuenta += 1;
            if siguiente == 0 {
                break;
            }
            desp += siguiente;
        }
        self.num_procesos = cuenta;
        self.procesos.retain(|_, p| p.gen == gen);
    }

    fn nuevo_proceso(&mut self, pid: u32, creacion: i64, nombre: String) -> Proceso {
        let clave = nombre.to_lowercase();
        let protegido = pid == 0 || pid == 4 || pid == self.pid_propio || es_critico(&clave);
        let ruta = if pid > 4 { ruta_de(pid, &mut self.buf_ruta) } else { None };
        let desc = match &ruta {
            Some(r) => self.descripciones.entry(r.clone()).or_insert_with(|| descripcion(r)).clone(),
            None => None,
        };
        let (visible, secundario) = nombre_visible(&nombre, desc);
        Proceso {
            pid,
            creacion,
            visible_min: visible.to_lowercase(),
            visible,
            secundario,
            ruta,
            protegido,
            clave,
            nombre,
            ..Default::default()
        }
    }

    fn muestrear_memoria_y_cpu(&mut self) {
        // SAFETY: estructura C de enteros; todo ceros es válido.
        let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        // SAFETY: estructura con su tamaño.
        if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
            self.ram_total = m.ullTotalPhys;
            self.ram_usada = m.ullTotalPhys.saturating_sub(m.ullAvailPhys);
        }
        let cero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut i, mut k, mut u) = (cero, cero, cero);
        // SAFETY: tres FILETIME locales.
        if unsafe { GetSystemTimes(&mut i, &mut k, &mut u) } != 0 {
            let (i, k, u) = (ft(i), ft(k), ft(u));
            if let Some((i0, k0, u0)) = self.tiempos {
                let total = k.wrapping_sub(k0) + u.wrapping_sub(u0);
                let ocupado = total.saturating_sub(i.wrapping_sub(i0));
                self.cpu = if total > 0 { (ocupado as f64 * 100.0 / total as f64).clamp(0.0, 100.0) as f32 } else { 0.0 };
            }
            self.tiempos = Some((i, k, u));
        }
    }

    fn aplicar_gpu(&mut self) {
        let g = &self.gpu;
        for p in self.procesos.values_mut() {
            p.gpu_ded = g.ded.get(&p.pid).copied().unwrap_or(0);
            p.gpu_comp = g.comp.get(&p.pid).copied().unwrap_or(0);
            p.gpu_uso = g.uso.get(&p.pid).copied().unwrap_or(0.0);
        }
        // Sin DXGI: al menos las tarjetas que vea PDH.
        if self.adaptadores.is_empty() && !g.ad_ded.is_empty() {
            let mut luids: Vec<u64> = g.ad_ded.keys().copied().collect();
            luids.sort_unstable();
            for (n, luid) in luids.into_iter().enumerate() {
                self.adaptadores.push(Adaptador { nombre: format!("GPU {}", n + 1), luid, ..Default::default() });
            }
        }
        for a in &mut self.adaptadores {
            a.usada = g.ad_ded.get(&a.luid).copied().unwrap_or(0);
            a.compartida = g.ad_comp.get(&a.luid).copied().unwrap_or(0);
            a.uso_pct = g.ad_uso.get(&a.luid).copied().unwrap_or(0.0);
        }
    }
}

// ------------------------------------------------------------------ funciones puras

/// Raíces que se pueden finalizar y, si `arbol`, sus descendientes (recorrido en anchura).
pub(crate) fn resolver(procs: &HashMap<u32, Proceso>, raices: &[u32], arbol: bool) -> Vec<u32> {
    let mut res = Vec::new();
    let mut vistos = HashSet::new();
    let mut cola = VecDeque::new();
    for &pid in raices {
        if let Some(p) = procs.get(&pid) {
            if !p.protegido && vistos.insert(pid) {
                res.push(pid);
                cola.push_back(p);
            }
        }
    }
    if !arbol {
        return res;
    }
    let mut hijos: HashMap<u32, Vec<&Proceso>> = HashMap::new();
    for p in procs.values() {
        if p.padre != p.pid {
            hijos.entry(p.padre).or_default().push(p);
        }
    }
    for l in hijos.values_mut() {
        l.sort_by_key(|p| p.pid);
    }
    while let Some(p) = cola.pop_front() {
        if p.clave == "explorer.exe" {
            continue; // nunca arrastrar todo el escritorio
        }
        let Some(l) = hijos.get(&p.pid) else { continue };
        for &c in l {
            // Un hijo creado antes que su «padre» es un PID reutilizado: no es su hijo de verdad.
            if c.protegido || c.creacion < p.creacion || !vistos.insert(c.pid) {
                continue;
            }
            res.push(c.pid);
            cola.push_back(c);
        }
    }
    res
}

fn quitar_exe(nombre: &str) -> &str {
    let n = nombre.len();
    if n > 4 && nombre.is_char_boundary(n - 4) && nombre[n - 4..].eq_ignore_ascii_case(".exe") {
        &nombre[..n - 4]
    } else {
        nombre
    }
}

/// (nombre para mostrar, secundario): la descripción del archivo si aporta algo distinto del nombre.
pub(crate) fn nombre_visible(nombre: &str, desc: Option<String>) -> (String, Option<String>) {
    let pelado = quitar_exe(nombre);
    match desc {
        Some(d) if !d.to_lowercase().eq(&pelado.to_lowercase()) && !d.to_lowercase().eq(&nombre.to_lowercase()) => {
            (d, Some(nombre.to_string()))
        }
        _ => (pelado.to_string(), None),
    }
}

// ------------------------------------------------------------------ llamadas nativas

fn leer<T: Copy>(b: &[u8], desp: usize) -> T {
    assert!(desp + size_of::<T>() <= b.len(), "lectura fuera del búfer");
    // SAFETY: comprobado que cabe; lectura sin alinear de un tipo plano.
    unsafe { std::ptr::read_unaligned(b.as_ptr().add(desp).cast()) }
}

/// Cadena UTF-16 apuntada por `ptr` (dirección absoluta dentro del búfer `b` que empieza en `base`).
fn cadena_en(b: &[u8], base: usize, ptr: usize, bytes: usize) -> Option<String> {
    if ptr == 0 || bytes == 0 || ptr < base || ptr - base + bytes > b.len() {
        return None;
    }
    let ini = ptr - base;
    let u: Vec<u16> = b[ini..ini + bytes].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    Some(String::from_utf16_lossy(&u))
}

fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

fn wz(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn creacion_de(h: HANDLE) -> Option<i64> {
    let cero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut c, mut e, mut k, mut u) = (cero, cero, cero, cero);
    // SAFETY: handle válido y cuatro FILETIME locales.
    (unsafe { GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) } != 0).then(|| ft(c) as i64)
}

fn ruta_de(pid: u32, buf: &mut [u16]) -> Option<String> {
    // SAFETY: OpenProcess solo lee sus parámetros.
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return None;
    }
    let mut n = buf.len() as u32;
    // SAFETY: búfer con su capacidad en caracteres; el handle se cierra después.
    let ok = unsafe { QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n) } != 0;
    // SAFETY: handle abierto arriba.
    unsafe { CloseHandle(h) };
    (ok && n > 0).then(|| String::from_utf16_lossy(&buf[..n as usize]))
}

/// Descripción del archivo (ficha de versión), como `FileVersionInfo.FileDescription` de .NET.
fn descripcion(ruta: &str) -> Option<String> {
    let r = wz(ruta);
    let mut h = 0u32;
    // SAFETY: ruta terminada en cero.
    let n = unsafe { GetFileVersionInfoSizeW(r.as_ptr(), &mut h) };
    if n == 0 {
        return None;
    }
    let mut datos = vec![0u8; n as usize];
    // SAFETY: búfer del tamaño pedido.
    if unsafe { GetFileVersionInfoW(r.as_ptr(), 0, n, datos.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    let consultar = |sub: &str| -> Option<(*const u8, u32)> {
        let s = wz(sub);
        let mut p = null_mut();
        let mut largo = 0u32;
        // SAFETY: bloque leído arriba; el puntero devuelto apunta dentro de `datos`.
        let ok = unsafe { VerQueryValueW(datos.as_ptr().cast(), s.as_ptr(), &mut p, &mut largo) } != 0;
        (ok && !p.is_null() && largo > 0).then_some((p as *const u8, largo))
    };
    let mut codigos = Vec::with_capacity(4);
    if let Some((p, largo)) = consultar("\\VarFileInfo\\Translation") {
        if largo >= 4 {
            // SAFETY: al menos 4 bytes dentro de `datos`.
            let (idioma, pagina) = unsafe { (std::ptr::read_unaligned(p.cast::<u16>()), std::ptr::read_unaligned(p.add(2).cast::<u16>())) };
            codigos.push(((idioma as u32) << 16) | pagina as u32);
        }
    }
    codigos.extend([0x0409_04B0, 0x0409_04E4, 0x0409_0000]);
    for c in codigos {
        if let Some((p, largo)) = consultar(&format!("\\StringFileInfo\\{c:08X}\\FileDescription")) {
            // SAFETY: `largo` caracteres UTF-16 dentro de `datos`.
            let u: Vec<u16> = (0..largo as usize).map(|i| unsafe { std::ptr::read_unaligned(p.cast::<u16>().add(i)) }).collect();
            let fin = u.iter().position(|&c| c == 0).unwrap_or(u.len());
            let s = String::from_utf16_lossy(&u[..fin]).trim().to_string();
            return (!s.is_empty()).then_some(s);
        }
    }
    None
}

/// Línea de comandos de otro proceso (NtQueryInformationProcess, clase 60).
fn leer_linea(pid: u32, buf: &mut Vec<u64>) -> Option<String> {
    // SAFETY: OpenProcess solo lee sus parámetros.
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return None;
    }
    if buf.is_empty() {
        buf.resize(8192 / 8, 0);
    }
    let mut ret = 0u32;
    let consultar = |buf: &mut Vec<u64>, ret: &mut u32| {
        // SAFETY: búfer propio con su tamaño en bytes.
        unsafe { NtQueryInformationProcess(h, ProcessCommandLineInformation, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, ret) }
    };
    let mut st = consultar(buf, &mut ret);
    if (st == STATUS_INFO_LENGTH_MISMATCH || st == STATUS_BUFFER_TOO_SMALL) && (ret as usize) > buf.len() * 8 && ret < (1 << 20) {
        *buf = vec![0u64; (ret as usize + 256).div_ceil(8)];
        st = consultar(buf, &mut ret);
    }
    // SAFETY: handle abierto arriba.
    unsafe { CloseHandle(h) };
    if st != 0 {
        return None;
    }
    // UNICODE_STRING: largo u16 en 0, puntero en 8; el texto va justo detrás, en el mismo búfer.
    // SAFETY: vista de bytes del búfer propio.
    let b: &[u8] = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast(), buf.len() * 8) };
    let largo = leer::<u16>(b, 0) as usize;
    let ptr = leer::<u64>(b, 8) as usize;
    cadena_en(b, b.as_ptr() as usize, ptr, largo)
}

/// ¿Corre este programa como administrador (token elevado)?
pub fn es_administrador() -> bool {
    let mut tok: HANDLE = null_mut();
    // SAFETY: pseudo-handle del propio proceso; el token se cierra abajo.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) } == 0 {
        return false;
    }
    let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut n = 0u32;
    // SAFETY: estructura con su tamaño.
    let ok = unsafe { GetTokenInformation(tok, TokenElevation, (&mut e as *mut TOKEN_ELEVATION).cast(), size_of::<TOKEN_ELEVATION>() as u32, &mut n) } != 0;
    // SAFETY: token abierto arriba.
    unsafe { CloseHandle(tok) };
    ok && e.TokenIsElevated != 0
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn mapa(v: Vec<Proceso>) -> HashMap<u32, Proceso> {
        v.into_iter().map(|p| (p.pid, p)).collect()
    }

    #[test]
    fn criticos_protegidos() {
        assert!(es_critico("svchost.exe"));
        assert!(es_critico("dwm.exe"));
        assert!(!es_critico("explorer.exe"));
        assert!(Proceso::de_prueba(4, 0, "System", 0).protegido);
        assert!(Proceso::de_prueba(900, 4, "csrss.exe", 0).protegido);
        assert!(!Proceso::de_prueba(901, 4, "chrome.exe", 0).protegido);
    }

    #[test]
    fn objetivos_sin_protegidos() {
        let m = mapa(vec![Proceso::de_prueba(10, 1, "lsass.exe", 0), Proceso::de_prueba(11, 1, "app.exe", 0)]);
        assert_eq!(resolver(&m, &[10, 11, 99], false), vec![11]);
    }

    #[test]
    fn arbol_con_descendientes() {
        let mut m = mapa(vec![
            Proceso::de_prueba(100, 1, "app.exe", 0),
            Proceso::de_prueba(101, 100, "hijo.exe", 0),
            Proceso::de_prueba(102, 101, "nieto.exe", 0),
            Proceso::de_prueba(103, 100, "svchost.exe", 0),
            Proceso::de_prueba(104, 1, "otro.exe", 0),
        ]);
        assert_eq!(resolver(&m, &[100], false), vec![100]);
        assert_eq!(resolver(&m, &[100], true), vec![100, 101, 102]);
        // PID reutilizado: un «hijo» más viejo que su padre no se arrastra.
        m.get_mut(&101).map(|p| p.creacion = 1);
        assert_eq!(resolver(&m, &[100], true), vec![100]);
    }

    #[test]
    fn explorer_no_arrastra_el_escritorio() {
        let m = mapa(vec![Proceso::de_prueba(200, 1, "explorer.exe", 0), Proceso::de_prueba(201, 200, "notepad.exe", 0)]);
        assert_eq!(resolver(&m, &[200], true), vec![200]);
    }

    #[test]
    fn nombres_visibles() {
        assert_eq!(nombre_visible("chrome.exe", Some("Google Chrome".into())), ("Google Chrome".into(), Some("chrome.exe".into())));
        assert_eq!(nombre_visible("notepad.exe", Some("NOTEPAD".into())), ("notepad".into(), None));
        assert_eq!(nombre_visible("Code.exe", None), ("Code".into(), None));
        assert_eq!(nombre_visible("System", None), ("System".into(), None));
    }

    #[test]
    fn foto_real_del_sistema() {
        let mut m = Monitor::nuevo();
        m.refrescar();
        assert!(m.num_procesos() > 10);
        assert!(m.ram_total() > m.ram_usada() && m.ram_usada() > 0);
        let yo = m.proceso(m.pid_propio()).expect("el propio proceso");
        assert!(yo.protegido && yo.ram_privada > 0);
        assert!(m.proceso(4).is_some_and(|p| p.protegido));
    }

    /// Solo toca un `ping` lanzado por la propia prueba.
    #[test]
    fn finalizar_un_proceso_propio() {
        let mut hijo = std::process::Command::new("ping")
            .args(["-t", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("lanzar ping");
        let pid = hijo.id();
        let mut m = Monitor::nuevo();
        m.refrescar();
        assert!(m.proceso(pid).is_some_and(|p| p.clave == "ping.exe" && !p.protegido));
        assert!(m.args(pid).is_some_and(|a| a.contains("127.0.0.1")));

        // Si el PID «cambió de dueño» (otra hora de creación), no se toca.
        let real = m.procesos.get(&pid).map(|p| p.creacion).unwrap_or_default();
        m.procesos.get_mut(&pid).map(|p| p.creacion = real + 1);
        let r = m.finalizar(&[pid]);
        assert_eq!((r.finalizados, r.desaparecidos), (0, 1));
        assert!(hijo.try_wait().expect("estado").is_none(), "no debía morir");

        // El propio Purga nunca.
        let yo = m.pid_propio();
        assert_eq!(m.finalizar(&[yo]).protegidos, 1);

        m.procesos.get_mut(&pid).map(|p| p.creacion = real);
        assert_eq!(m.resolver_objetivos(&[pid], true), vec![pid]);
        let r = m.finalizar(&[pid]);
        assert_eq!(r.finalizados, 1, "{r:?}");
        assert!(r.ram_liberada > 0);
        let estado = hijo.wait().expect("esperar");
        assert_eq!(estado.code(), Some(1));
    }
}
