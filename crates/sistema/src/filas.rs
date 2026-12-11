//! Filas de la lista de procesos: filtro, agrupación por app, orden y apps desplegadas.
//!
//! Es lógica pura (sin ventana) para poder probarla; el panel la llama en cada refresco.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use crate::Proceso;

/// Columnas de la lista, en el orden en que se ven.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Columna {
    Nombre = 0,
    /// «CANT. / PID»: instancias en las filas de app, PID en las de proceso.
    Pid = 1,
    Cpu = 2,
    Ram = 3,
    Vram = 4,
    Compartida = 5,
    Gpu = 6,
}

impl Columna {
    pub const TODAS: [Columna; 7] =
        [Columna::Nombre, Columna::Pid, Columna::Cpu, Columna::Ram, Columna::Vram, Columna::Compartida, Columna::Gpu];
}

pub struct Opciones<'a> {
    /// Modo «Memoria gráfica»: solo procesos que usan la GPU.
    pub gpu: bool,
    /// Agrupar por app (por nombre de ejecutable).
    pub agrupar: bool,
    /// Texto de búsqueda (nombre, descripción o comienzo del PID).
    pub consulta: &'a str,
    pub columna: Columna,
    pub desc: bool,
    /// Claves de las apps desplegadas (se ven sus procesos uno por uno).
    pub desplegadas: &'a HashSet<String>,
}

/// Una fila: una app (grupo de procesos con el mismo ejecutable) o un proceso suelto.
#[derive(Clone, Debug, Default)]
pub struct Fila {
    /// «n:chrome.exe» en las apps, «p:1234:<creación>» en los procesos.
    pub clave: String,
    pub nombre: String,
    pub visible: String,
    pub secundario: Option<String>,
    pub ruta: Option<String>,
    /// PID del primer proceso.
    pub pid: u32,
    pub cantidad: u32,
    pub pids: Vec<u32>,
    pub ram: u64,
    pub gpu_ded: u64,
    pub gpu_comp: u64,
    pub cpu: f32,
    pub gpu_uso: f32,
    pub protegido: bool,
    /// Proceso mostrado debajo de su app desplegada.
    pub hija: bool,
    pub desplegable: bool,
    pub desplegada: bool,
    /// En las hijas: la clave de su app.
    pub grupo: Option<String>,
    /// Si la fila es de un solo proceso, su PID (para leer sus argumentos).
    pub proceso: Option<u32>,
    visible_min: String,
}

impl Fila {
    fn sumar(&mut self, p: &Proceso) {
        if self.cantidad == 0 {
            self.nombre = p.nombre.clone();
            self.visible = p.visible.clone();
            self.visible_min = p.visible_min.clone();
            self.secundario = p.secundario.clone();
            self.pid = p.pid;
        } else if self.secundario.is_none() && p.secundario.is_some() {
            self.visible = p.visible.clone();
            self.visible_min = p.visible_min.clone();
            self.secundario = p.secundario.clone();
        }
        if self.ruta.is_none() {
            self.ruta = p.ruta.clone();
        }
        self.cantidad += 1;
        self.pids.push(p.pid);
        self.ram += p.ram_privada;
        self.gpu_ded += p.gpu_ded;
        self.gpu_comp += p.gpu_comp;
        self.cpu += p.cpu;
        self.gpu_uso = (self.gpu_uso + p.gpu_uso).min(100.0);
        self.protegido |= p.protegido;
    }

    fn de_proceso(p: &Proceso) -> Fila {
        let mut f = Fila { clave: format!("p:{}:{}", p.pid, p.creacion), proceso: Some(p.pid), ..Default::default() };
        f.sumar(p);
        f
    }

    fn sin_gpu(&self) -> bool {
        self.gpu_ded == 0 && self.gpu_comp == 0 && self.gpu_uso < 0.05
    }
}

fn sin_gpu(p: &Proceso) -> bool {
    p.gpu_ded == 0 && p.gpu_comp == 0 && p.gpu_uso < 0.05
}

fn coincide(p: &Proceso, q: &str, q_min: &str) -> bool {
    q.is_empty() || p.clave.contains(q_min) || p.visible_min.contains(q_min) || p.pid.to_string().starts_with(q)
}

fn comparar(a: &Fila, b: &Fila, o: &Opciones) -> Ordering {
    let c = match o.columna {
        Columna::Nombre => a.visible_min.cmp(&b.visible_min),
        Columna::Pid if o.agrupar && !a.hija => a.cantidad.cmp(&b.cantidad),
        Columna::Pid => a.pid.cmp(&b.pid),
        Columna::Cpu => a.cpu.total_cmp(&b.cpu),
        Columna::Ram => a.ram.cmp(&b.ram),
        Columna::Vram => a.gpu_ded.cmp(&b.gpu_ded),
        Columna::Compartida => a.gpu_comp.cmp(&b.gpu_comp),
        Columna::Gpu => a.gpu_uso.total_cmp(&b.gpu_uso),
    };
    let c = if o.desc { c.reverse() } else { c };
    c.then_with(|| a.clave.cmp(&b.clave))
}

/// Construye las filas visibles (sin el proceso «Idle»).
pub fn construir<'a>(procesos: impl Iterator<Item = &'a Proceso>, o: &Opciones) -> Vec<Fila> {
    let q = o.consulta.trim();
    let q_min = q.to_lowercase();
    let mut filas: Vec<Fila> = Vec::new();
    let mut miembros: Vec<Vec<&Proceso>> = Vec::new();
    let mut indice: HashMap<&str, usize> = HashMap::new();
    for p in procesos {
        if p.pid == 0 || !coincide(p, q, &q_min) {
            continue;
        }
        if o.agrupar {
            let i = *indice.entry(p.clave.as_str()).or_insert_with(|| {
                filas.push(Fila { clave: format!("n:{}", p.clave), ..Default::default() });
                miembros.push(Vec::new());
                filas.len() - 1
            });
            filas[i].sumar(p);
            miembros[i].push(p);
        } else {
            filas.push(Fila::de_proceso(p));
        }
    }
    if !o.agrupar {
        if o.gpu {
            filas.retain(|f| !f.sin_gpu());
        }
        filas.sort_by(|a, b| comparar(a, b, o));
        return filas;
    }

    let mut grupos: Vec<(Fila, Vec<&Proceso>)> = filas.into_iter().zip(miembros).filter(|(f, _)| !o.gpu || !f.sin_gpu()).collect();
    grupos.sort_by(|a, b| comparar(&a.0, &b.0, o));
    let mut todas = Vec::with_capacity(grupos.len() + 32);
    for (mut g, ms) in grupos {
        g.desplegable = g.cantidad > 1;
        g.desplegada = g.desplegable && o.desplegadas.contains(&g.clave);
        if g.cantidad == 1 {
            g.proceso = Some(g.pid);
        }
        let desplegada = g.desplegada;
        let clave = g.clave.clone();
        todas.push(g);
        if !desplegada {
            continue;
        }
        let mut hijas: Vec<Fila> = ms
            .into_iter()
            .filter(|p| !o.gpu || !sin_gpu(p))
            .map(|p| {
                let mut f = Fila::de_proceso(p);
                f.hija = true;
                f.grupo = Some(clave.clone());
                f
            })
            .collect();
        hijas.sort_by(|a, b| comparar(a, b, o));
        todas.extend(hijas);
    }
    todas
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn procs() -> Vec<Proceso> {
        let mut v = vec![
            Proceso::de_prueba(0, 0, "Idle", 0),
            Proceso::de_prueba(4, 0, "System", 100),
            Proceso::de_prueba(10, 1, "chrome.exe", 500),
            Proceso::de_prueba(11, 10, "chrome.exe", 300),
            Proceso::de_prueba(12, 10, "chrome.exe", 200),
            Proceso::de_prueba(20, 1, "Code.exe", 800),
            Proceso::de_prueba(30, 1, "notepad.exe", 50),
        ];
        v[2].visible = "Google Chrome".into();
        v[2].visible_min = "google chrome".into();
        v[2].secundario = Some("chrome.exe".into());
        v[3].gpu_ded = 1000;
        v[5].gpu_uso = 12.0;
        v
    }

    fn opc<'a>(agrupar: bool, gpu: bool, q: &'a str, d: &'a HashSet<String>) -> Opciones<'a> {
        Opciones { gpu, agrupar, consulta: q, columna: Columna::Ram, desc: true, desplegadas: d }
    }

    #[test]
    fn agrupa_por_app_y_ordena() {
        let p = procs();
        let d = HashSet::new();
        let f = construir(p.iter(), &opc(true, false, "", &d));
        let claves: Vec<&str> = f.iter().map(|f| f.clave.as_str()).collect();
        assert_eq!(claves, ["n:chrome.exe", "n:code.exe", "n:system", "n:notepad.exe"]);
        assert_eq!(f[0].cantidad, 3);
        assert_eq!(f[0].ram, 1000);
        assert_eq!(f[0].visible, "Google Chrome");
        assert_eq!(f[0].pids, [10, 11, 12]);
        assert!(f[0].desplegable && !f[0].desplegada);
        assert_eq!(f[0].proceso, None);
        assert_eq!(f[1].proceso, Some(20));
        assert!(f[2].protegido);
    }

    #[test]
    fn apps_desplegadas_muestran_sus_procesos() {
        let p = procs();
        let d: HashSet<String> = ["n:chrome.exe".to_string()].into();
        let f = construir(p.iter(), &opc(true, false, "", &d));
        assert!(f[0].desplegada);
        let hijas: Vec<u32> = f[1..4].iter().map(|f| f.pid).collect();
        assert_eq!(hijas, [10, 11, 12]);
        assert!(f[1..4].iter().all(|f| f.hija && f.grupo.as_deref() == Some("n:chrome.exe")));
        assert_eq!(f[4].clave, "n:code.exe");
    }

    #[test]
    fn sin_agrupar_y_orden_por_pid() {
        let p = procs();
        let d = HashSet::new();
        let mut o = opc(false, false, "", &d);
        o.columna = Columna::Pid;
        o.desc = false;
        let f = construir(p.iter(), &o);
        assert_eq!(f.iter().map(|f| f.pid).collect::<Vec<_>>(), [4, 10, 11, 12, 20, 30]);
        assert!(f[0].clave.starts_with("p:4:"));
    }

    #[test]
    fn busqueda_por_nombre_descripcion_y_pid() {
        let p = procs();
        let d = HashSet::new();
        assert_eq!(construir(p.iter(), &opc(false, false, "GOOGLE", &d)).len(), 1);
        assert_eq!(construir(p.iter(), &opc(true, false, "chrome", &d))[0].cantidad, 3);
        assert_eq!(construir(p.iter(), &opc(false, false, "1", &d)).len(), 3); // 10, 11, 12
        assert!(construir(p.iter(), &opc(true, false, "zzz", &d)).is_empty());
    }

    #[test]
    fn modo_gpu_solo_lo_que_usa_la_gpu() {
        let p = procs();
        let d: HashSet<String> = ["n:chrome.exe".to_string()].into();
        let mut o = opc(true, true, "", &d);
        o.columna = Columna::Vram;
        let f = construir(p.iter(), &o);
        let claves: Vec<&str> = f.iter().map(|f| f.clave.as_str()).collect();
        // chrome (una hija con VRAM) y Code (uso de GPU sin memoria)
        assert_eq!(claves, ["n:chrome.exe", "p:11:110", "n:code.exe"]);
    }
}
