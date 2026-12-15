//! Motor de lectura (C#: `Engine`): lectura incremental de los JSONL de Claude Code y Codex y de las
//! bases SQLite de Antigravity, cuenta activa a lo largo del tiempo, fusión de cuentas y vista.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::config::{Config, CuentaCfg};
use crate::hora::{self, Zona, FT_A_UNIX, MAX_SEGUNDOS_NET};
use crate::json::{buscar, hash_texto, Json};
use crate::pb::Pb;
use crate::sqlite::Base;
use crate::vista::{Limite, Tipo, Tot, Vista, VistaCuenta, VistaGrupo};

const PREFIJO: usize = 512;
/// Líneas mayores (anómalas) se ignoran.
const MAX_LINEA: usize = 32 << 20;
/// Tope para los archivos de cuenta.
const MAX_COMPARTIDO: u64 = 32 << 20;
/// 10 billones: ningún evento real se acerca.
const MAX_EVENTO: i64 = 10_000_000_000_000;
/// Diferencia entre los «ticks» de .NET (desde el año 1) y FILETIME (desde 1601).
const TICKS_FT: i64 = 504_911_232_000_000_000;

const M_ROL_ASISTENTE: &[u8] = b"\"role\":\"assistant\"";
const M_TOKEN_COUNT: &[u8] = b"\"token_count\"";
const M_TURN_CONTEXT: &[u8] = b"\"turn_context\"";
const M_SESSION_META: &[u8] = b"\"session_meta\"";

// ---------------------------------------------------------------- estructuras internas

/// Diccionario que no distingue mayúsculas en la clave y recuerda el orden de inserción
/// (como el `Dictionary` con `OrdinalIgnoreCase` del C#).
#[derive(Clone, Debug)]
pub(crate) struct MapaCi<V> {
    orden: Vec<(String, V)>,
    indice: HashMap<String, usize>,
}

impl<V> Default for MapaCi<V> {
    fn default() -> Self {
        MapaCi { orden: vec![], indice: HashMap::new() }
    }
}

impl<V> MapaCi<V> {
    fn clave(k: &str) -> String {
        k.to_lowercase()
    }
    pub fn get(&self, k: &str) -> Option<&V> {
        self.indice.get(&Self::clave(k)).map(|&i| &self.orden[i].1)
    }
    pub fn insertar(&mut self, k: &str, v: V) {
        match self.indice.get(&Self::clave(k)) {
            Some(&i) => self.orden[i].1 = v,
            None => {
                self.indice.insert(Self::clave(k), self.orden.len());
                self.orden.push((k.to_string(), v));
            }
        }
    }
    pub fn iter(&self) -> impl Iterator<Item = (&String, &V)> {
        self.orden.iter().map(|(k, v)| (k, v))
    }
    pub fn len(&self) -> usize {
        self.orden.len()
    }
}

impl<V: Default> MapaCi<V> {
    pub fn entrada(&mut self, k: &str) -> &mut V {
        let i = match self.indice.get(&Self::clave(k)) {
            Some(&i) => i,
            None => {
                self.indice.insert(Self::clave(k), self.orden.len());
                self.orden.push((k.to_string(), V::default()));
                self.orden.len() - 1
            }
        };
        &mut self.orden[i].1
    }
}

/// Estado de lectura de un archivo (C#: `FileState`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct EstadoArchivo {
    /// JSONL: bytes procesados. SQLite: último idx de paso leído.
    pub desplazamiento: i64,
    /// Codex: último acumulado del archivo.
    pub l_in: i64,
    pub l_cache: i64,
    pub l_cw: i64,
    pub l_out: i64,
    /// Codex: modelo activo.
    pub modelo: Option<String>,
    /// Codex: cuenta de la sesión.
    pub cuenta: Option<String>,
    /// SQLite: firma (fecha y tamaño) de .db y .db-wal.
    pub firma: i64,
}

impl EstadoArchivo {
    fn reiniciar(&mut self) {
        self.desplazamiento = 0;
        self.l_in = 0;
        self.l_cache = 0;
        self.l_cw = 0;
        self.l_out = 0;
        self.modelo = None;
    }
}

/// Cambio de cuenta activa (C#: `Switch`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Cambio {
    pub desde: i64,
    pub cuenta: String,
}

/// Datos acumulados de una cuenta (C#: `AcctData`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct DatosCuenta {
    /// Día `aaaammdd` -> (modelo, tokens), en orden de aparición.
    pub dias: HashMap<i32, Vec<(String, Tot)>>,
    pub lim_ts: i64,
    pub primario: Option<Limite>,
    pub secundario: Option<Limite>,
    pub plan: Option<String>,
    pub ultimo_evento: i64,
    /// Minuto Unix -> tokens (ventanas de 5 h).
    pub minutos: HashMap<i32, i64>,
}

impl DatosCuenta {
    #[allow(clippy::too_many_arguments)]
    pub fn sumar(&mut self, dia: i32, modelo: &str, i: i64, cr: i64, cw: i64, o: i64, unix: i64) {
        let total = i.wrapping_add(cr).wrapping_add(cw).wrapping_add(o);
        if i < 0 || cr < 0 || cw < 0 || o < 0 || total > MAX_EVENTO {
            return; // datos imposibles: se ignoran
        }
        let m = self.minutos.entry((unix / 60) as i32).or_insert(0);
        *m = m.wrapping_add(total);
        let v = self.dias.entry(dia).or_default();
        let t = match v.iter().position(|(n, _)| n == modelo) {
            Some(k) => &mut v[k].1,
            None => {
                v.push((modelo.to_string(), Tot::default()));
                let k = v.len() - 1;
                &mut v[k].1
            }
        };
        t.sumar(&Tot { entrada: i, cache_leida: cr, cache_escrita: cw, salida: o });
    }

    fn tiene_datos(&self) -> bool {
        self.dias.values().any(|m| m.iter().any(|(_, t)| t.total() > 0))
    }
}

/// Una herramienta (C#: `Provider`).
#[derive(Clone, Debug)]
pub(crate) struct Proveedor {
    pub tipo: Tipo,
    pub nombre: &'static str,
    pub raices: Vec<PathBuf>,
    /// Ruta (en minúsculas) -> estado.
    pub archivos: HashMap<String, EstadoArchivo>,
    pub cuentas: MapaCi<DatosCuenta>,
    /// Hash del evento -> día.
    pub vistos: HashMap<i64, i32>,
    /// Cuenta activa a lo largo del tiempo.
    pub linea_tiempo: Vec<Cambio>,
    pub ultima_obs: i64,
    pub correos: MapaCi<String>,
    pub modelos: HashMap<i64, String>,
    /// Última cuenta activa vista.
    pub cuenta_activa: Option<String>,
    pub ticks_archivo_activo: i64,
}

impl Proveedor {
    fn nuevo(tipo: Tipo, nombre: &'static str, raices: Vec<PathBuf>) -> Proveedor {
        Proveedor {
            tipo,
            nombre,
            raices,
            archivos: HashMap::new(),
            cuentas: MapaCi::default(),
            vistos: HashMap::new(),
            linea_tiempo: vec![],
            ultima_obs: 0,
            correos: MapaCi::default(),
            modelos: HashMap::new(),
            cuenta_activa: None,
            ticks_archivo_activo: 0,
        }
    }

    pub(crate) fn vaciar(&mut self) {
        self.archivos.clear();
        self.cuentas = MapaCi::default();
        self.vistos.clear();
        self.linea_tiempo.clear();
        self.ultima_obs = 0;
        self.correos = MapaCi::default();
        self.modelos.clear();
    }

    fn cuenta(&mut self, clave: &str) -> &mut DatosCuenta {
        self.cuentas.entrada(clave)
    }

    /// Cuenta que tenía la sesión iniciada en el instante `unix` ("" = desconocida).
    pub(crate) fn cuenta_en(&self, unix: i64) -> String {
        let mut a = "";
        for s in &self.linea_tiempo {
            if s.desde <= unix {
                a = &s.cuenta;
            } else {
                break;
            }
        }
        a.to_string()
    }

    /// Anota la cuenta activa observada ahora. `pista` es la hora real del cambio si se conoce.
    pub(crate) fn registrar_cuenta(&mut self, cuenta: &str, pista: i64, ahora: i64) -> bool {
        let actual = self.linea_tiempo.last().map(|c| c.cuenta.clone());
        let mut cambiado = false;
        if actual.as_ref().is_none_or(|c| c.to_lowercase() != cuenta.to_lowercase()) {
            let mut desde = ahora;
            if actual.is_some() && pista > self.ultima_obs && pista <= ahora {
                desde = pista;
            }
            self.linea_tiempo.push(Cambio { desde, cuenta: cuenta.to_string() });
            cambiado = true;
        }
        self.ultima_obs = ahora;
        cambiado
    }

    fn disponible(&self) -> bool {
        self.raices.iter().any(|r| r.is_dir())
    }

    /// ¿Ha cambiado el archivo de la cuenta activa desde la última lectura?
    fn sin_cambios(&mut self, ruta: &Path) -> bool {
        let t = std::fs::metadata(ruta).map(|m| m.last_write_time() as i64).unwrap_or(0);
        if t == self.ticks_archivo_activo && self.cuenta_activa.is_some() {
            return true;
        }
        self.ticks_archivo_activo = t;
        false
    }
}

/// Datos de una lectura.
pub(crate) struct Ctx {
    pub zona: Zona,
    pub dia_corte: i32,
    /// Se ignoran fechas futuras.
    pub dia_max: i32,
}

/// Progreso de la lectura en curso (C#: `Engine.Progress`). Se puede clonar y leer desde otro hilo.
#[derive(Clone, Debug, Default)]
pub struct Progreso(Arc<Mutex<Option<String>>>);

impl Progreso {
    /// Texto como «Claude Code 42%» mientras se lee mucho; `None` si no hay lectura larga en curso.
    pub fn leer(&self) -> Option<String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    fn poner(&self, v: Option<String>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = v;
    }
}

/// Motor de lectura. Es `Send`: se puede mover a un hilo de fondo; la vista se copia con [`Motor::vista`].
pub struct Motor {
    usar_cache: bool,
    seguir_cuentas: bool,
    pub(crate) proveedores: Vec<Proveedor>,
    actual: Vista,
    progreso: Progreso,
    buf: Vec<u8>,
    linea: Vec<u8>,
    ruta_cache: PathBuf,
    claude_json: Option<PathBuf>,
    cfg: Config,
}

impl Motor {
    /// Crea el motor con las herramientas activadas en `cfg`. Con `usar_cache` carga y guarda el
    /// estado en `%LOCALAPPDATA%\Purga\tokens.cache`; con `seguir_cuentas` anota qué cuenta tiene la
    /// sesión iniciada en cada lectura.
    pub fn nuevo(cfg: &Config, usar_cache: bool, seguir_cuentas: bool) -> Motor {
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
        Motor::con_cache(cfg, usar_cache, seguir_cuentas, local.join("Purga").join("tokens.cache"))
    }

    pub(crate) fn con_cache(cfg: &Config, usar_cache: bool, seguir_cuentas: bool, ruta_cache: PathBuf) -> Motor {
        let mut proveedores = vec![];
        if cfg.mostrar_claude {
            proveedores.push(Proveedor::nuevo(Tipo::Claude, "Claude Code", vec![Path::new(&cfg.dir_claude).join("projects")]));
        }
        if cfg.mostrar_codex {
            let d = Path::new(&cfg.dir_codex);
            proveedores.push(Proveedor::nuevo(Tipo::Codex, "ChatGPT · Codex", vec![d.join("sessions"), d.join("archived_sessions")]));
        }
        if cfg.mostrar_antigravity {
            let d = Path::new(&cfg.dir_gemini);
            proveedores.push(Proveedor::nuevo(
                Tipo::Antigravity,
                "Antigravity",
                vec![d.join("antigravity").join("conversations"), d.join("antigravity-cli").join("conversations")],
            ));
        }
        let mut m = Motor {
            usar_cache,
            seguir_cuentas,
            proveedores,
            actual: Vista { grupos: vec![], actualizado: Default::default(), actualizado_unix: 0, hoy: 0 },
            progreso: Progreso::default(),
            buf: vec![0; 1 << 16],
            linea: Vec::with_capacity(1 << 16),
            ruta_cache,
            claude_json: None,
            cfg: cfg.clone(),
        };
        if usar_cache {
            m.cargar_cache();
        }
        m.actual = m.construir_vista(cfg);
        m
    }

    /// Asa del progreso, para leerlo desde el hilo de la interfaz mientras se escanea.
    pub fn progreso(&self) -> Progreso {
        self.progreso.clone()
    }

    /// Copia de la última vista construida (al crear el motor o al terminar cada [`Motor::escanear`]).
    pub fn vista(&self) -> Vista {
        self.actual.clone()
    }

    /// Construye una vista nueva con la configuración dada (p. ej. tras ocultar una cuenta) sin leer nada.
    #[cfg(test)]
    pub fn vista_con(&mut self, cfg: &Config) -> Vista {
        self.cfg = cfg.clone();
        self.actual = self.construir_vista(cfg);
        self.actual.clone()
    }

    pub(crate) fn firma(&self) -> String {
        let mut s = self.cfg.dias.to_string();
        for p in &self.proveedores {
            s.push('|');
            s.push_str(p.tipo.clave());
            for r in &p.raices {
                s.push(';');
                s.push_str(&r.to_string_lossy().to_lowercase());
            }
        }
        s
    }

    /// Lee lo nuevo de todas las fuentes y reconstruye la vista. Añade a `cfg.cuentas` las cuentas
    /// nuevas que aparezcan; devuelve `true` si lo hizo (entonces hay que guardar `cfg`).
    pub fn escanear(&mut self, cfg: &mut Config) -> bool {
        self.cfg = cfg.clone();
        let dias = cfg.dias.clamp(1, 3650);
        let ahora = hora::ahora_unix();
        let mut zona = Zona::actual();
        let hoy = zona.dias_locales(ahora);
        let corte_unix = zona.medianoche_utc(hoy - (dias as i64 - 1));
        let corte_ft = ((corte_unix + FT_A_UNIX).max(0) as u64).saturating_mul(10_000_000);
        let mut ctx = Ctx { zona, dia_corte: hora::clave_de_dias(hoy - (dias as i64 - 1)), dia_max: hora::clave_de_dias(hoy + 1) };
        let mut cambiado = false;
        let mut provs = std::mem::take(&mut self.proveedores);
        for p in provs.iter_mut() {
            if self.seguir_cuentas {
                cambiado |= self.observar_cuenta(p, cfg, ahora);
            }
            if p.tipo == Tipo::Antigravity {
                cambiado |= escanear_sqlite(p, &mut ctx, corte_ft, &self.progreso);
            } else {
                cambiado |= self.escanear_jsonl(p, &mut ctx, corte_ft);
            }
            cambiado |= podar(p, ctx.dia_corte, ahora, dias);
        }
        self.proveedores = provs;
        let sucio = self.seguir_cuentas && fusionar_cuentas(&self.proveedores, cfg);
        if self.linea.capacity() > 1 << 18 {
            self.linea = Vec::with_capacity(1 << 16);
        }
        self.progreso.poner(None);
        self.cfg = cfg.clone();
        self.actual = self.construir_vista(cfg);
        if cambiado && self.usar_cache {
            self.guardar_cache();
        }
        sucio
    }

    // ------------------------------------------------------------ cuentas activas

    fn observar_cuenta(&mut self, p: &mut Proveedor, cfg: &Config, ahora: i64) -> bool {
        let leido = match p.tipo {
            Tipo::Claude => self.leer_cuenta_claude(p, cfg),
            Tipo::Codex => {
                leer_auth_codex(p, cfg);
                None
            }
            Tipo::Antigravity => leer_cuenta_antigravity(p, cfg).map(|c| (c, 0)),
        };
        match leido {
            Some((cuenta, pista)) if p.tipo != Tipo::Codex && !cuenta.is_empty() => p.registrar_cuenta(&cuenta, pista, ahora),
            _ => false,
        }
    }

    /// La cuenta está en ~/.claude.json (o en CLAUDE_CONFIG_DIR\.claude.json). Dentro de ~/.claude
    /// puede haber otro .claude.json sin la cuenta: se usa el primero que tenga "oauthAccount".
    fn ruta_claude_json(&mut self, cfg: &Config) -> Option<PathBuf> {
        if let Some(f) = &self.claude_json {
            if f.is_file() {
                return Some(f.clone());
            }
        }
        let dir = PathBuf::from(cfg.dir_claude.trim_end_matches(['\\', '/']));
        let padre = dir.parent().map(Path::to_path_buf);
        let mut c = vec![];
        if let Some(pa) = &padre {
            if dir.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(".claude")) {
                c.push(pa.join(".claude.json"));
            }
        }
        c.push(dir.join(".claude.json"));
        if let Some(pa) = &padre {
            c.push(pa.join(".claude.json"));
        }
        for f in c {
            if f.is_file() {
                if let Ok(b) = leer_compartido(&f) {
                    if buscar(&b, b"\"oauthAccount\"").is_some() {
                        self.claude_json = Some(f.clone());
                        return Some(f);
                    }
                }
            }
        }
        None
    }

    fn leer_cuenta_claude(&mut self, p: &mut Proveedor, cfg: &Config) -> Option<(String, i64)> {
        let ruta = self.ruta_claude_json(cfg)?;
        if p.sin_cambios(&ruta) {
            return p.cuenta_activa.clone().map(|c| (c, 0));
        }
        let b = leer_compartido(&ruta).ok()?;
        let j = Json::nuevo(&b);
        let raiz = j.ws(0);
        let oa = j.claves(Some(raiz), [b"oauthAccount"])[0];
        if j.byte(oa) != b'{' {
            return None;
        }
        let k = j.claves(oa, [b"emailAddress", b"profileFetchedAt"]);
        let correo = j.texto(k[0]).filter(|c| !c.is_empty())?;
        let pista = j.entero(k[1]) / 1000;
        p.cuenta_activa = Some(correo.clone());
        Some((correo, pista))
    }

    // ------------------------------------------------------------ JSONL (Claude Code, Codex)

    fn escanear_jsonl(&mut self, p: &mut Proveedor, ctx: &mut Ctx, corte_ft: u64) -> bool {
        let mut cambiado = false;
        let mut pendientes = vec![];
        for r in &p.raices {
            if r.is_dir() {
                recorrer(&ruta_larga(r), ".jsonl", corte_ft, &mut pendientes);
            }
        }
        cambiado |= quitar_desaparecidos(p, &pendientes);

        let total: u64 = pendientes
            .iter()
            .map(|f| match p.archivos.get(&f.clave) {
                Some(st) => (f.largo as i64 - st.desplazamiento).max(0) as u64,
                None => f.largo,
            })
            .sum();
        let mut hecho: u64 = 0;
        for f in &pendientes {
            let mut st = match p.archivos.remove(&f.clave) {
                Some(st) => st,
                None => {
                    cambiado = true;
                    EstadoArchivo::default()
                }
            };
            let largo = f.largo as i64;
            if largo < st.desplazamiento || st.desplazamiento < 0 {
                st.reiniciar();
            }
            if largo != st.desplazamiento {
                let antes = st.desplazamiento;
                // Un archivo con problemas (borrado o a medio escribir) no detiene el resto.
                let _ = leer_archivo(&f.ruta, p, &mut st, ctx, &mut self.buf, &mut self.linea);
                hecho += (st.desplazamiento - antes).max(0) as u64;
                if st.desplazamiento != antes {
                    cambiado = true;
                }
                if total > 64 << 20 {
                    self.progreso.poner(Some(format!("{} {}%", p.nombre, (100.0 * hecho as f64 / total as f64) as i32)));
                }
            }
            p.archivos.insert(f.clave.clone(), st);
        }
        cambiado
    }

    // ------------------------------------------------------------ vista

    fn construir_vista(&self, cfg: &Config) -> Vista {
        let ahora = hora::ahora_unix();
        let mut zona = Zona::actual();
        let hoy = zona.dias_locales(ahora);
        let dias = cfg.dias.clamp(1, 3650) as usize;
        let mut v = Vista { grupos: vec![], actualizado: zona.fecha_local(ahora), actualizado_unix: ahora, hoy: 0 };
        for p in &self.proveedores {
            if !p.disponible() {
                continue;
            }
            let mut g = VistaGrupo { tipo: p.tipo, nombre: p.nombre.to_string(), filas: vec![], hoy: 0 };
            let todas: Vec<&CuentaCfg> = cfg.cuentas.iter().filter(|a| a.tipo == p.tipo.clave()).collect();
            let sin_asignar = p.cuentas.get("");
            let reclamante = todas.iter().position(|a| a.historial).or(if todas.len() == 1 { Some(0) } else { None });
            for (i, a) in todas.iter().enumerate() {
                if a.oculta {
                    continue;
                }
                let mut partes = vec![];
                if let Some(d) = p.cuentas.get(&a.id) {
                    partes.push(d);
                }
                if reclamante == Some(i) {
                    if let Some(u) = sin_asignar {
                        partes.push(u);
                    }
                }
                let nombre = if a.nombre.is_empty() { &a.id } else { &a.nombre };
                let mut av = hacer_vista(p.tipo, &partes, &a.id, nombre, hoy, dias, ahora);
                av.limite_diario = a.limite_diario;
                av.limite_5h = a.limite_5h;
                av.limite_semana = a.limite_semanal;
                av.activa = p.cuenta_activa.as_ref().is_some_and(|c| !c.is_empty() && c.to_lowercase() == a.id.to_lowercase());
                av.correo = if p.tipo == Tipo::Codex { a.correo.clone() } else { a.id.clone() };
                g.filas.push(av);
            }
            if let Some(u) = sin_asignar {
                if reclamante.is_none() && u.tiene_datos() {
                    let nombre = if todas.is_empty() { p.nombre } else { "Sin asignar" };
                    let mut av = hacer_vista(p.tipo, &[u], "", nombre, hoy, dias, ahora);
                    av.sin_asignar = !todas.is_empty();
                    g.filas.push(av);
                }
            }
            if p.tipo == Tipo::Claude {
                if let Some(l) = crate::plan_claude::leer(&crate::plan_claude::carpeta(Path::new(&cfg.dir_claude))) {
                    aplicar_plan_claude(&mut g, &l);
                }
            }
            g.hoy = g.filas.iter().map(|r| r.hoy.total()).sum();
            v.hoy += g.hoy;
            if !g.filas.is_empty() {
                v.grupos.push(g);
            }
        }
        v
    }

    /// Volcado de comprobación en TSV, idéntico al de `Tokenmeter.exe --dump` (saltos de línea `\r\n`).
    #[cfg(test)]
    pub fn volcado(&self) -> String {
        let ahora = hora::ahora_unix();
        let mut s = String::new();
        for p in &self.proveedores {
            s.push_str(&format!(
                "# {} files={} events={} switches={}\r\n",
                p.nombre,
                p.archivos.len(),
                p.vistos.len(),
                p.linea_tiempo.len()
            ));
            let mut cuentas: Vec<(&String, &DatosCuenta)> = p.cuentas.iter().collect();
            cuentas.sort_by(|a, b| a.0.cmp(b.0));
            for (k, a) in cuentas {
                let nombre = if k.is_empty() { "-" } else { k.as_str() };
                let mut dias: Vec<&i32> = a.dias.keys().collect();
                dias.sort();
                for d in dias {
                    let mut modelos: Vec<&(String, Tot)> = a.dias[d].iter().collect();
                    modelos.sort_by(|x, y| x.0.cmp(&y.0));
                    for (m, t) in modelos {
                        s.push_str(&format!(
                            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\r\n",
                            p.tipo.clave(),
                            nombre,
                            d,
                            m,
                            t.entrada,
                            t.cache_leida,
                            t.cache_escrita,
                            t.salida,
                            t.total()
                        ));
                    }
                }
                let (bloque, fin, rec) = bloques(&[a], ahora);
                s.push_str(&format!("block5h\t{nombre}\t{bloque}\t{fin}\t{rec}\r\n"));
                if let Some(l) = &a.primario {
                    s.push_str(&format!("limit5h\t{}\t{}\t{}\r\n", k, numero_net(l.pct), l.reinicio));
                }
                if let Some(l) = &a.secundario {
                    s.push_str(&format!("limitWeek\t{}\t{}\t{}\r\n", k, numero_net(l.pct), l.reinicio));
                }
            }
        }
        s
    }

    /// Sustituye la vista por datos inventados, para capturas (C#: `LoadDemo`).
    pub fn cargar_demo(&mut self) {
        self.actual = crate::demo::vista_demo();
    }

    pub(crate) fn ruta_cache(&self) -> &Path {
        &self.ruta_cache
    }
}

/// Lee un archivo que otra aplicación puede tener abierto (hasta 32 MB).
fn leer_compartido(ruta: &Path) -> io::Result<Vec<u8>> {
    let mut f = File::open(ruta)?;
    if f.metadata()?.len() > MAX_COMPARTIDO {
        return Err(io::Error::other("archivo demasiado grande"));
    }
    let mut b = vec![];
    f.read_to_end(&mut b)?;
    Ok(b)
}

fn leer_cuenta_antigravity(p: &mut Proveedor, cfg: &Config) -> Option<String> {
    let ruta = Path::new(&cfg.dir_antigravity_app).join("app_storage.json");
    if !ruta.is_file() {
        return None;
    }
    if p.sin_cambios(&ruta) {
        return p.cuenta_activa.clone();
    }
    let b = leer_compartido(&ruta).ok()?;
    let j = Json::nuevo(&b);
    let correo = j.texto(j.claves(Some(j.ws(0)), [b"agy.onboarding.lastLoginUsername"])[0]).filter(|c| !c.is_empty())?;
    p.cuenta_activa = Some(correo.clone());
    Some(correo)
}

/// auth.json de Codex: solo se leen el id de cuenta y el correo del id_token (nunca se guardan tokens).
fn leer_auth_codex(p: &mut Proveedor, cfg: &Config) {
    let ruta = Path::new(&cfg.dir_codex).join("auth.json");
    if !ruta.is_file() || p.sin_cambios(&ruta) {
        return;
    }
    let Ok(b) = leer_compartido(&ruta) else { return };
    let j = Json::nuevo(&b);
    let tok = j.claves(Some(j.ws(0)), [b"tokens"])[0];
    if j.byte(tok) != b'{' {
        return;
    }
    let k = j.claves(tok, [b"account_id", b"id_token"]);
    let Some(id) = j.texto(k[0]).filter(|s| !s.is_empty()) else { return };
    p.cuenta_activa = Some(id.clone());
    let Some(idt) = j.texto(k[1]).filter(|s| !s.is_empty()) else { return };
    let Some(parte) = idt.split('.').nth(1) else { return };
    let mut s: String = parte.chars().map(|c| match c {
        '-' => '+',
        '_' => '/',
        c => c,
    }).collect();
    while s.len() % 4 != 0 {
        s.push('=');
    }
    let Some(carga) = base64(&s) else { return };
    let pj = Json::nuevo(&carga);
    if let Some(correo) = pj.texto(pj.claves(Some(pj.ws(0)), [b"email"])[0]).filter(|c| !c.is_empty()) {
        p.correos.insertar(&id, correo);
    }
}

/// Base64 estándar con relleno (como `Convert.FromBase64String`; ignora espacios).
pub(crate) fn base64(s: &str) -> Option<Vec<u8>> {
    let limpio: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    if limpio.len() % 4 != 0 {
        return None;
    }
    let relleno = limpio.iter().rev().take_while(|&&c| c == b'=').count();
    if relleno > 2 {
        return None;
    }
    let valor = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let datos = &limpio[..limpio.len() - relleno];
    let mut sal = Vec::with_capacity(datos.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for &c in datos {
        acc = (acc << 6) | valor(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            sal.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(sal)
}

/// Añade a la configuración las cuentas nuevas que aparecen en los datos. Devuelve si cambió algo.
fn fusionar_cuentas(proveedores: &[Proveedor], cfg: &mut Config) -> bool {
    let mut sucio = false;
    for p in proveedores {
        let tipo = p.tipo.clave();
        let mut claves: Vec<String> = p.cuentas.iter().map(|(k, _)| k.clone()).filter(|k| !k.is_empty()).collect();
        for s in &p.linea_tiempo {
            if !claves.contains(&s.cuenta) {
                claves.push(s.cuenta.clone());
            }
        }
        if p.tipo == Tipo::Codex {
            if let Some(a) = p.cuenta_activa.as_ref().filter(|a| !a.is_empty()) {
                if !claves.contains(a) {
                    claves.push(a.clone());
                }
            }
        }
        for k in &claves {
            let mut correo = p.correos.get(k).cloned();
            if p.tipo != Tipo::Codex {
                correo = Some(k.clone());
            }
            let correo = correo.filter(|c| !c.is_empty());
            match cfg.buscar_mut(tipo, k) {
                None => {
                    cfg.cuentas.push(CuentaCfg {
                        tipo: tipo.to_string(),
                        id: k.clone(),
                        correo: correo.clone().unwrap_or_default(),
                        nombre: nombre_por_defecto(p.tipo, k, correo.as_deref()),
                        ..Default::default()
                    });
                    sucio = true;
                }
                Some(a) => {
                    if p.tipo == Tipo::Codex && a.correo.is_empty() {
                        if let Some(c) = correo {
                            if a.nombre == nombre_por_defecto(p.tipo, k, None) {
                                a.nombre = c.clone();
                            }
                            a.correo = c;
                            sucio = true;
                        }
                    }
                }
            }
        }
    }
    sucio
}

fn nombre_por_defecto(tipo: Tipo, clave: &str, correo: Option<&str>) -> String {
    if let Some(c) = correo.filter(|c| !c.is_empty()) {
        return c.to_string();
    }
    if tipo == Tipo::Codex {
        return format!("ChatGPT {}", clave.chars().take(8).collect::<String>());
    }
    clave.to_string()
}

/// Archivo encontrado al recorrer las carpetas.
pub(crate) struct Pendiente {
    ruta: PathBuf,
    clave: String,
    largo: u64,
}

/// Prefijo `\\?\` para admitir rutas de más de 260 caracteres (habituales en ~/.claude/projects).
pub(crate) fn ruta_larga(p: &Path) -> PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let w: Vec<u16> = abs.as_os_str().encode_wide().collect();
    let pre = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    if w.starts_with(&pre(r"\\?\")) {
        return abs;
    }
    let mut o = if w.starts_with(&pre(r"\\")) {
        let mut o = pre(r"\\?\UNC\");
        o.extend_from_slice(&w[2..]);
        o
    } else {
        let mut o = pre(r"\\?\");
        o.extend_from_slice(&w);
        o
    };
    o.shrink_to_fit();
    PathBuf::from(std::ffi::OsString::from_wide(&o))
}

/// Recorre `dir` (primero sus archivos, luego sus subcarpetas, en el orden del sistema) y anota los
/// archivos con la extensión dada modificados desde `corte_ft` (FILETIME).
fn recorrer(dir: &Path, ext: &str, corte_ft: u64, todo: &mut Vec<Pendiente>) {
    let Ok(lector) = std::fs::read_dir(dir) else { return };
    let mut subcarpetas = vec![];
    for e in lector {
        let Ok(e) = e else { break };
        let Ok(tipo) = e.file_type() else { continue };
        let ruta = e.path();
        if tipo.is_dir() || (tipo.is_symlink() && ruta.is_dir()) {
            subcarpetas.push(ruta);
            continue;
        }
        let nombre = e.file_name().to_string_lossy().to_lowercase();
        if !nombre.ends_with(ext) {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        if md.last_write_time() >= corte_ft {
            let clave = ruta.to_string_lossy().to_lowercase();
            todo.push(Pendiente { ruta, clave, largo: md.len() });
        }
    }
    for d in subcarpetas {
        recorrer(&d, ext, corte_ft, todo);
    }
}

fn quitar_desaparecidos(p: &mut Proveedor, todo: &[Pendiente]) -> bool {
    let presentes: HashSet<&str> = todo.iter().map(|f| f.clave.as_str()).collect();
    let antes = p.archivos.len();
    p.archivos.retain(|k, _| presentes.contains(k.as_str()));
    p.archivos.len() != antes
}

fn podar(p: &mut Proveedor, dia_corte: i32, ahora: i64, dias: i32) -> bool {
    let mut algo = false;
    let min_corte = ((ahora / 60) as i32).wrapping_sub(dias * 1440);
    for (_, a) in p.cuentas.orden.iter_mut() {
        let antes = a.dias.len();
        a.dias.retain(|&d, _| d >= dia_corte);
        algo |= a.dias.len() != antes;
        a.minutos.retain(|&mk, _| mk >= min_corte);
    }
    let antes = p.vistos.len();
    p.vistos.retain(|_, &mut d| d >= dia_corte);
    algo || p.vistos.len() != antes
}

/// Lee lo nuevo de un JSONL desde `st.desplazamiento`. Solo se procesan líneas completas; la última, si
/// no termina en salto de línea, se deja para la próxima lectura.
pub(crate) fn leer_archivo(
    ruta: &Path,
    p: &mut Proveedor,
    st: &mut EstadoArchivo,
    ctx: &mut Ctx,
    buf: &mut [u8],
    linea: &mut Vec<u8>,
) -> io::Result<()> {
    let mut f = File::open(ruta)?;
    f.seek(SeekFrom::Start(st.desplazamiento as u64))?;
    let mut pos = st.desplazamiento;
    let mut bytes_linea: i64 = 0;
    let mut saltar = false;
    linea.clear();
    loop {
        let n = match f.read(buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let mut i = 0;
        while i < n {
            let nl = buf[i..n].iter().position(|&c| c == b'\n').map_or(n, |k| i + k);
            let tomar = nl - i;
            bytes_linea += tomar as i64;
            if !saltar {
                if linea.len() + tomar > MAX_LINEA {
                    saltar = true;
                    linea.clear();
                } else {
                    linea.extend_from_slice(&buf[i..nl]);
                    if linea.len() >= PREFIJO && !deseada(p.tipo, linea) {
                        saltar = true;
                        linea.clear();
                    }
                }
            }
            if nl == n {
                break;
            }
            if !saltar && !linea.is_empty() && deseada(p.tipo, linea) {
                procesar_linea(p, st, ctx, linea);
            }
            pos += bytes_linea + 1;
            bytes_linea = 0;
            linea.clear();
            saltar = false;
            i = nl + 1;
        }
    }
    st.desplazamiento = pos;
    Ok(())
}

/// ¿Puede la línea traer uso? Se mira solo el principio.
fn deseada(tipo: Tipo, linea: &[u8]) -> bool {
    let ini = &linea[..linea.len().min(PREFIJO)];
    if tipo == Tipo::Codex {
        return buscar(ini, M_TOKEN_COUNT).is_some() || buscar(ini, M_TURN_CONTEXT).is_some() || buscar(ini, M_SESSION_META).is_some();
    }
    buscar(ini, M_ROL_ASISTENTE).is_some()
}

pub(crate) fn procesar_linea(p: &mut Proveedor, st: &mut EstadoArchivo, ctx: &mut Ctx, linea: &[u8]) {
    let j = Json::nuevo(linea);
    let raiz = j.ws(0);
    if raiz >= linea.len() || linea[raiz] != b'{' {
        return;
    }
    if p.tipo == Tipo::Codex {
        procesar_codex(p, st, &j, raiz, ctx);
    } else {
        procesar_claude(p, &j, raiz, ctx);
    }
}

/// Claude Code: varias líneas comparten message.id + requestId con el mismo uso; se cuenta una vez.
fn procesar_claude(p: &mut Proveedor, j: &Json, raiz: usize, ctx: &mut Ctx) {
    let r = j.claves(Some(raiz), [b"type", b"message", b"requestId", b"timestamp"]);
    if !j.es_texto(r[0], "assistant") {
        return;
    }
    let msg = r[1];
    if j.byte(msg) != b'{' {
        return;
    }
    let m = j.claves(msg, [b"id", b"model", b"usage"]);
    let u = m[2];
    if j.byte(u) != b'{' {
        return;
    }
    let Some(modelo) = j.texto(m[1]) else { return };
    if modelo == "<synthetic>" {
        return;
    }
    let us = j.claves(u, [b"input_tokens", b"cache_creation_input_tokens", b"cache_read_input_tokens", b"output_tokens"]);
    let (inp, cw, cr, outp) = (j.entero(us[0]), j.entero(us[1]), j.entero(us[2]), j.entero(us[3]));
    if inp + cw + cr + outp == 0 {
        return;
    }
    let Some(unix) = j.hora(r[3]) else { return };
    let dia = ctx.zona.dia(unix);
    if dia < ctx.dia_corte || dia > ctx.dia_max {
        return;
    }
    let h = if m[0].is_some() && r[2].is_some() { j.hash(m[0], r[2]) } else { j.hash(r[3], u) };
    if p.vistos.contains_key(&h) {
        return;
    }
    p.vistos.insert(h, dia);
    let cuenta = p.cuenta_en(unix);
    let a = p.cuenta(&cuenta);
    a.sumar(dia, &modelo, inp, cr, cw, outp, unix);
    if unix > a.ultimo_evento {
        a.ultimo_evento = unix;
    }
}

/// Codex: token_count trae el acumulado de la sesión; se suma la diferencia con el anterior.
/// Las sesiones bifurcadas repiten eventos del padre: se detectan por hash y no se cuentan.
fn procesar_codex(p: &mut Proveedor, st: &mut EstadoArchivo, j: &Json, raiz: usize, ctx: &mut Ctx) {
    let r = j.claves(Some(raiz), [b"timestamp", b"type", b"payload"]);
    let pl = r[2];
    if j.byte(pl) != b'{' {
        return;
    }
    if j.es_texto(r[1], "session_meta") {
        let cuenta = j.texto(j.claves(pl, [b"creator_account_id"])[0]);
        if let Some(c) = cuenta.filter(|c| !c.is_empty()) {
            if st.cuenta.is_none() {
                st.cuenta = Some(c);
            }
        }
        return;
    }
    let pk = j.claves(pl, [b"type", b"info", b"rate_limits", b"model"]);
    if j.es_texto(r[1], "turn_context") {
        if let Some(m) = j.texto(pk[3]).filter(|m| !m.is_empty()) {
            st.modelo = Some(m);
        }
        return;
    }
    if !j.es_texto(pk[0], "token_count") {
        return;
    }
    let Some(unix) = j.hora(r[0]) else { return };
    let clave = st.cuenta.clone().unwrap_or_default();
    let a = p.cuenta(&clave);

    let rl = pk[2];
    if j.byte(rl) == b'{' {
        let lk = j.claves(rl, [b"limit_id", b"primary", b"secondary", b"plan_type"]);
        let id = j.texto(lk[0]);
        if id.as_deref().is_none_or(|i| i == "codex") && unix >= a.lim_ts {
            a.lim_ts = unix;
            (a.primario, a.secundario) = por_ventana(leer_limite(j, lk[1]), leer_limite(j, lk[2]));
            if let Some(plan) = j.texto(lk[3]) {
                a.plan = Some(plan);
            }
        }
    }

    let info = pk[1];
    if j.byte(info) != b'{' {
        return;
    }
    let tu = j.claves(info, [b"total_token_usage"])[0];
    if j.byte(tu) != b'{' {
        return;
    }
    let t = j.claves(tu, [b"input_tokens", b"cached_input_tokens", b"cache_write_input_tokens", b"output_tokens"]);
    let (cin, cca, ccw, cout) = (j.entero(t[0]), j.entero(t[1]), j.entero(t[2]), j.entero(t[3]));
    let (d_in, mut d_ca, mut d_cw, d_out) = if cin + cout < st.l_in + st.l_out || cin < st.l_in || cout < st.l_out {
        (cin, cca, ccw, cout) // el acumulado se reinició
    } else {
        (cin - st.l_in, cca - st.l_cache, ccw - st.l_cw, cout - st.l_out)
    };
    st.l_in = cin;
    st.l_cache = cca;
    st.l_cw = ccw;
    st.l_out = cout;
    if d_in + d_out <= 0 {
        return;
    }
    let dia = ctx.zona.dia(unix);
    if dia < ctx.dia_corte || dia > ctx.dia_max {
        return;
    }
    let h = j.hash(r[0], tu);
    if p.vistos.contains_key(&h) {
        return;
    }
    p.vistos.insert(h, dia);
    d_ca = d_ca.max(0);
    d_cw = d_cw.max(0);
    let nueva = (d_in - d_ca - d_cw).max(0); // input_tokens incluye la caché
    let modelo = st.modelo.clone().unwrap_or_else(|| "codex".to_string());
    let a = p.cuenta(&clave);
    a.sumar(dia, &modelo, nueva, d_ca, d_cw, d_out, unix);
    if unix > a.ultimo_evento {
        a.ultimo_evento = unix;
    }
}

/// Coloca los límites de Codex en (5 h, semana) según la duración de su ventana, no según si
/// vienen como «primary» o «secondary»: en el plan Pro, «primary» es la semanal y no hay de 5 h.
/// Una ventana de más de un día cuenta como semanal; sin ventana, se respeta la posición.
fn por_ventana(primero: Option<Limite>, segundo: Option<Limite>) -> (Option<Limite>, Option<Limite>) {
    let larga = |l: &Limite| l.ventana_min > 24 * 60;
    let (mut corto, mut largo) = (None, None);
    for (l, en_segundo) in [(primero, false), (segundo, true)] {
        let Some(l) = l else { continue };
        let a_largo = if l.ventana_min > 0 { larga(&l) } else { en_segundo };
        let hueco = if a_largo { &mut largo } else { &mut corto };
        if hueco.is_none() {
            *hueco = Some(l);
        }
    }
    (corto, largo)
}

fn leer_limite(j: &Json, at: Option<usize>) -> Option<Limite> {
    if j.byte(at) != b'{' {
        return None;
    }
    let k = j.claves(at, [b"used_percent", b"window_minutes", b"resets_at"]);
    k[0]?;
    Some(Limite { pct: j.decimal(k[0]), ventana_min: j.entero(k[1]) as i32, reinicio: j.entero(k[2]) })
}

// ------------------------------------------------------------ SQLite (Antigravity)
// Cada paso con uso del modelo guarda en metadata (protobuf): 1.1 = fecha (s), 9 = uso
// (1 modelo, 2 entrada, 3 salida, 5 caché leída, 7 id de respuesta).

fn ticks_net(md: &std::fs::Metadata) -> i64 {
    (md.last_write_time() as i64).wrapping_add(TICKS_FT)
}

fn escanear_sqlite(p: &mut Proveedor, ctx: &mut Ctx, corte_ft: u64, progreso: &Progreso) -> bool {
    let mut cambiado = false;
    let mut pendientes: Vec<(Pendiente, std::fs::Metadata)> = vec![];
    for raiz in &p.raices {
        if !raiz.is_dir() {
            continue;
        }
        let Ok(lector) = std::fs::read_dir(raiz) else { continue };
        for e in lector {
            let Ok(e) = e else { break };
            if !e.file_type().is_ok_and(|t| !t.is_dir()) {
                continue;
            }
            if !e.file_name().to_string_lossy().to_lowercase().ends_with(".db") {
                continue;
            }
            let Ok(md) = e.metadata() else { continue };
            let ruta = e.path();
            let mut wal = ruta.clone().into_os_string();
            wal.push("-wal");
            let mut reciente = md.last_write_time();
            if let Ok(w) = std::fs::metadata(&wal) {
                reciente = reciente.max(w.last_write_time());
            }
            if reciente >= corte_ft {
                let clave = ruta.to_string_lossy().to_lowercase();
                let largo = md.len();
                pendientes.push((Pendiente { ruta, clave, largo }, md));
            }
        }
    }
    let solo: Vec<Pendiente> = pendientes.iter().map(|(f, _)| Pendiente { ruta: f.ruta.clone(), clave: f.clave.clone(), largo: f.largo }).collect();
    cambiado |= quitar_desaparecidos(p, &solo);
    let total = pendientes.len();
    for (hecho, (f, md)) in pendientes.iter().enumerate() {
        let mut st = match p.archivos.remove(&f.clave) {
            Some(st) => st,
            None => {
                cambiado = true;
                EstadoArchivo { desplazamiento: -1, ..Default::default() }
            }
        };
        let mut wal = f.ruta.clone().into_os_string();
        wal.push("-wal");
        let mut firma = ticks_net(md) ^ (f.largo as i64).wrapping_mul(7919);
        if let Ok(w) = std::fs::metadata(&wal) {
            firma ^= ticks_net(&w).wrapping_mul(31).wrapping_add(w.len() as i64);
        }
        if firma != st.firma {
            if leer_db_antigravity(p, &f.ruta, &mut st, ctx) {
                st.firma = firma;
                cambiado = true;
            }
            if total > 20 {
                progreso.poner(Some(format!("{} {}%", p.nombre, 100 * (hecho + 1) / total)));
            }
        }
        p.archivos.insert(f.clave.clone(), st);
    }
    cambiado
}

pub(crate) fn leer_db_antigravity(p: &mut Proveedor, ruta: &Path, st: &mut EstadoArchivo, ctx: &mut Ctx) -> bool {
    let Some(db) = Base::abrir_solo_lectura(ruta) else { return false };
    let texto_ruta = ruta.to_string_lossy();
    // Se repasan los últimos pasos por si se completaron después.
    let desde = if st.desplazamiento < 0 { -1 } else { st.desplazamiento - 64 };
    let mut max = st.desplazamiento;
    let ok = db.consultar_blobs("SELECT idx, metadata FROM steps WHERE idx > ?1 ORDER BY idx", desde, false, |idx, blob| {
        if idx > max {
            max = idx;
        }
        let m = Pb::nuevo(blob);
        let (Some(u), Some(t)) = (m.sub(9), m.sub(1)) else { return true };
        let secs = t.entero(1);
        if secs <= 0 {
            return true;
        }
        let (inp, outp, cr) = (u.entero(2), u.entero(3), u.entero(5));
        if inp.wrapping_add(outp).wrapping_add(cr) == 0 {
            return true;
        }
        if secs > MAX_SEGUNDOS_NET {
            return false; // fecha imposible: en el C# esto lanzaba una excepción y se descartaba la lectura
        }
        let dia = ctx.zona.dia(secs);
        if dia < ctx.dia_corte || dia > ctx.dia_max {
            return true;
        }
        let h = match u.sub(7) {
            Some(rid) => rid.hash(),
            None => hash_texto(&format!("{texto_ruta}#{idx}")),
        };
        if p.vistos.contains_key(&h) {
            return true;
        }
        p.vistos.insert(h, dia);
        let cuenta = p.cuenta_en(secs);
        let modelo = modelo_antigravity(&mut p.modelos, &db, u.entero(1));
        let a = p.cuenta(&cuenta);
        a.sumar(dia, &modelo, inp, cr, 0, outp, secs);
        if secs > a.ultimo_evento {
            a.ultimo_evento = secs;
        }
        true
    });
    if !ok {
        return false;
    }
    st.desplazamiento = max;
    true
}

/// Nombre del modelo a partir de su número interno (se busca una vez en gen_metadata).
fn modelo_antigravity(modelos: &mut HashMap<i64, String>, db: &Base, codigo: i64) -> String {
    if let Some(n) = modelos.get(&codigo) {
        return if n.is_empty() { "antigravity".to_string() } else { n.clone() };
    }
    modelos.insert(codigo, String::new());
    db.consultar_blobs("SELECT data FROM gen_metadata ORDER BY idx DESC LIMIT 1", -1, true, |_, blob| {
        if let Some(uno) = Pb::nuevo(blob).sub(1) {
            let c = uno.entero(3);
            if let Some(n) = uno.texto(19).filter(|n| !n.is_empty()) {
                if c > 0 {
                    modelos.insert(c, n);
                }
            }
        }
        true
    });
    match modelos.get(&codigo) {
        Some(n) if !n.is_empty() => n.clone(),
        _ => "antigravity".to_string(),
    }
}

// ------------------------------------------------------------ vista

/// Pone los límites reales del plan de Claude en la cuenta con la sesión iniciada (o en la única
/// fila, si no hay cuentas configuradas). Claude Code no dice de qué cuenta son: son de la activa.
fn aplicar_plan_claude(g: &mut VistaGrupo, l: &crate::plan_claude::LimitesClaude) {
    let i = g.filas.iter().position(|f| f.activa).or(if g.filas.len() == 1 { Some(0) } else { None });
    if let Some(f) = i.and_then(|i| g.filas.get_mut(i)) {
        f.primario = l.cinco_h;
        f.secundario = l.semana;
    }
}

fn hacer_vista(tipo: Tipo, partes: &[&DatosCuenta], clave: &str, nombre: &str, hoy: i64, dias: usize, ahora: i64) -> VistaCuenta {
    let mut v = VistaCuenta::nueva(tipo, format!("{}|{}", tipo as i32, clave), nombre.to_string());
    for a in partes {
        if a.lim_ts > 0 {
            v.primario = a.primario;
            v.secundario = a.secundario;
            v.plan = a.plan.clone();
        }
        if a.ultimo_evento > v.ultimo_evento {
            v.ultimo_evento = a.ultimo_evento;
        }
    }
    let mut por_dia = vec![0i64; dias];
    let mut modelos: Vec<(String, i64)> = vec![];
    for d in 0..dias {
        let k = hora::clave_de_dias(hoy - d as i64);
        for a in partes {
            let Some(m) = a.dias.get(&k) else { continue };
            for (mdl, t) in m {
                por_dia[d] += t.total();
                if d == 0 {
                    v.hoy.sumar(t);
                    match modelos.iter_mut().find(|(n, _)| n == mdl) {
                        Some(x) => x.1 += t.total(),
                        None => modelos.push((mdl.clone(), t.total())),
                    }
                }
            }
        }
        if d < 7 {
            v.d7 += por_dia[d];
        }
        v.d30 += por_dia[d];
        if por_dia[d] > v.max30 {
            v.max30 = por_dia[d];
        }
        if d < 14 {
            v.spark[13 - d] = por_dia[d];
        }
    }
    for d in 0..dias.saturating_sub(6) {
        let w: i64 = por_dia[d..d + 7].iter().sum();
        if w > v.rec_semana {
            v.rec_semana = w;
        }
    }
    let (bloque, fin, rec) = bloques(partes, ahora);
    v.rec_5h = rec;
    if fin > 0 {
        v.bloque = bloque;
        v.fin_bloque = fin;
    }
    let mut mejor = -1i64;
    for (n, t) in modelos {
        if t > mejor {
            mejor = t;
            v.modelo_top = Some(n);
        }
    }
    v
}

/// Ventanas de 5 h como las del plan: empiezan con el primer mensaje tras terminar la anterior.
/// Devuelve (tokens de la ventana en curso, fin de la ventana en curso, récord); los dos primeros son 0
/// si la última ventana ya terminó.
pub(crate) fn bloques(partes: &[&DatosCuenta], ahora: i64) -> (i64, i64, i64) {
    let mut suma: HashMap<i32, i64> = HashMap::new();
    for a in partes {
        for (&k, &v) in &a.minutos {
            let e = suma.entry(k).or_insert(0);
            *e = e.wrapping_add(v);
        }
    }
    let mut claves: Vec<i32> = suma.keys().copied().collect();
    claves.sort_unstable();
    let (mut inicio, mut fin, mut tot, mut rec) = (-1i64, -1i64, 0i64, 0i64);
    for mk in claves {
        let t = mk as i64 * 60;
        if inicio < 0 || t >= fin {
            rec = rec.max(tot);
            inicio = t;
            fin = t + 5 * 3600;
            tot = 0;
        }
        tot = tot.wrapping_add(suma[&mk]);
    }
    rec = rec.max(tot);
    if fin > ahora {
        (tot, fin, rec)
    } else {
        (0, 0, rec)
    }
}

/// Número con el formato de `double.ToString()` de .NET Framework («G» con 15 cifras significativas).
#[cfg(test)]
pub(crate) fn numero_net(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if x == 0.0 {
        return "0".into();
    }
    let s = format!("{:.14e}", x.abs());
    let (mant, exp) = s.split_once('e').unwrap_or((&s, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let cifras: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let cifras = cifras.trim_end_matches('0');
    let cifras = if cifras.is_empty() { "0" } else { cifras };
    let signo = if x < 0.0 { "-" } else { "" };
    if exp >= 15 || exp <= -5 {
        let (a, b) = cifras.split_at(1);
        let frac = if b.is_empty() { String::new() } else { format!(".{b}") };
        let se = if exp < 0 { '-' } else { '+' };
        return format!("{signo}{a}{frac}E{se}{:02}", exp.abs());
    }
    if exp >= 0 {
        let e = exp as usize + 1;
        if cifras.len() <= e {
            format!("{signo}{cifras}{}", "0".repeat(e - cifras.len()))
        } else {
            format!("{signo}{}.{}", &cifras[..e], &cifras[e..])
        }
    } else {
        format!("{signo}0.{}{cifras}", "0".repeat((-exp - 1) as usize))
    }
}

#[cfg(test)]
mod pruebas;
