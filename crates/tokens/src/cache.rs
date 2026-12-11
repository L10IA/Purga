//! Caché en disco del estado de lectura (`%LOCALAPPDATA%\Purga\tokens.cache`).
//!
//! Formato propio, binario y en little-endian: `PURGATOK`, versión (u32), firma (texto con los días y
//! las carpetas) y, por cada herramienta, sus archivos, cuentas, eventos vistos, línea de tiempo,
//! correos y modelos. Si el archivo está dañado, es de otra versión o de otra configuración, se
//! descarta sin error y se vuelve a leer todo.

use std::collections::HashMap;

use crate::motor::{Cambio, DatosCuenta, EstadoArchivo, MapaCi, Motor, Proveedor};
use crate::vista::{Limite, Tot};

const MAGIA: &[u8; 8] = b"PURGATOK";
const VERSION: u32 = 1;

struct Escritor(Vec<u8>);

impl Escritor {
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn i32(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn i64(&mut self, v: i64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f64(&mut self, v: f64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn texto(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s.as_bytes());
    }
    fn opcion(&mut self, s: &Option<String>) {
        self.texto(s.as_deref().unwrap_or(""));
    }
    fn limite(&mut self, l: &Option<Limite>) {
        match l {
            None => self.0.push(0),
            Some(l) => {
                self.0.push(1);
                self.f64(l.pct);
                self.i32(l.ventana_min);
                self.i64(l.reinicio);
            }
        }
    }
}

struct Lector<'a> {
    b: &'a [u8],
    i: usize,
}

impl Lector<'_> {
    fn tomar(&mut self, n: usize) -> Option<&[u8]> {
        let fin = self.i.checked_add(n)?;
        let s = self.b.get(self.i..fin)?;
        self.i = fin;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.tomar(1)?[0])
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.tomar(4)?.try_into().ok()?))
    }
    fn i32(&mut self) -> Option<i32> {
        Some(i32::from_le_bytes(self.tomar(4)?.try_into().ok()?))
    }
    fn i64(&mut self) -> Option<i64> {
        Some(i64::from_le_bytes(self.tomar(8)?.try_into().ok()?))
    }
    fn f64(&mut self) -> Option<f64> {
        Some(f64::from_le_bytes(self.tomar(8)?.try_into().ok()?))
    }
    /// Número de elementos; nunca más que los bytes que quedan (evita reservar memoria de más).
    fn cuenta(&mut self) -> Option<usize> {
        let n = self.u32()? as usize;
        (n <= self.b.len() - self.i).then_some(n)
    }
    fn texto(&mut self) -> Option<String> {
        let n = self.cuenta()?;
        String::from_utf8(self.tomar(n)?.to_vec()).ok()
    }
    fn opcion(&mut self) -> Option<Option<String>> {
        let s = self.texto()?;
        Some((!s.is_empty()).then_some(s))
    }
    fn limite(&mut self) -> Option<Option<Limite>> {
        match self.u8()? {
            0 => Some(None),
            1 => Some(Some(Limite { pct: self.f64()?, ventana_min: self.i32()?, reinicio: self.i64()? })),
            _ => None,
        }
    }
}

fn escribir_proveedor(w: &mut Escritor, p: &Proveedor) {
    w.u32(p.archivos.len() as u32);
    for (k, f) in &p.archivos {
        w.texto(k);
        w.i64(f.desplazamiento);
        w.i64(f.l_in);
        w.i64(f.l_cache);
        w.i64(f.l_cw);
        w.i64(f.l_out);
        w.opcion(&f.modelo);
        w.opcion(&f.cuenta);
        w.i64(f.firma);
    }
    w.u32(p.cuentas.len() as u32);
    for (k, a) in p.cuentas.iter() {
        w.texto(k);
        w.u32(a.dias.len() as u32);
        for (d, m) in &a.dias {
            w.i32(*d);
            w.u32(m.len() as u32);
            for (n, t) in m {
                w.texto(n);
                w.i64(t.entrada);
                w.i64(t.cache_leida);
                w.i64(t.cache_escrita);
                w.i64(t.salida);
            }
        }
        w.i64(a.ultimo_evento);
        w.i64(a.lim_ts);
        w.opcion(&a.plan);
        w.u32(a.minutos.len() as u32);
        for (mk, v) in &a.minutos {
            w.i32(*mk);
            w.i64(*v);
        }
        w.limite(&a.primario);
        w.limite(&a.secundario);
    }
    w.u32(p.vistos.len() as u32);
    for (h, d) in &p.vistos {
        w.i64(*h);
        w.i32(*d);
    }
    w.u32(p.linea_tiempo.len() as u32);
    for s in &p.linea_tiempo {
        w.i64(s.desde);
        w.texto(&s.cuenta);
    }
    w.i64(p.ultima_obs);
    w.u32(p.correos.len() as u32);
    for (k, v) in p.correos.iter() {
        w.texto(k);
        w.texto(v);
    }
    w.u32(p.modelos.len() as u32);
    for (k, v) in &p.modelos {
        w.i64(*k);
        w.texto(v);
    }
}

fn leer_proveedor(r: &mut Lector, p: &mut Proveedor) -> Option<()> {
    p.vaciar();
    for _ in 0..r.cuenta()? {
        let k = r.texto()?;
        let f = EstadoArchivo {
            desplazamiento: r.i64()?,
            l_in: r.i64()?,
            l_cache: r.i64()?,
            l_cw: r.i64()?,
            l_out: r.i64()?,
            modelo: r.opcion()?,
            cuenta: r.opcion()?,
            firma: r.i64()?,
        };
        p.archivos.insert(k, f);
    }
    let mut cuentas = MapaCi::default();
    for _ in 0..r.cuenta()? {
        let k = r.texto()?;
        let mut a = DatosCuenta::default();
        for _ in 0..r.cuenta()? {
            let d = r.i32()?;
            let mut m = vec![];
            for _ in 0..r.cuenta()? {
                let n = r.texto()?;
                m.push((n, Tot { entrada: r.i64()?, cache_leida: r.i64()?, cache_escrita: r.i64()?, salida: r.i64()? }));
            }
            a.dias.insert(d, m);
        }
        a.ultimo_evento = r.i64()?;
        a.lim_ts = r.i64()?;
        a.plan = r.opcion()?;
        let mut minutos = HashMap::new();
        for _ in 0..r.cuenta()? {
            let mk = r.i32()?;
            minutos.insert(mk, r.i64()?);
        }
        a.minutos = minutos;
        a.primario = r.limite()?;
        a.secundario = r.limite()?;
        cuentas.insertar(&k, a);
    }
    p.cuentas = cuentas;
    for _ in 0..r.cuenta()? {
        let h = r.i64()?;
        p.vistos.insert(h, r.i32()?);
    }
    for _ in 0..r.cuenta()? {
        let desde = r.i64()?;
        p.linea_tiempo.push(Cambio { desde, cuenta: r.texto()? });
    }
    p.ultima_obs = r.i64()?;
    for _ in 0..r.cuenta()? {
        let k = r.texto()?;
        p.correos.insertar(&k, r.texto()?);
    }
    for _ in 0..r.cuenta()? {
        let k = r.i64()?;
        p.modelos.insert(k, r.texto()?);
    }
    Some(())
}

impl Motor {
    /// Estado de lectura en bytes.
    pub(crate) fn serializar_cache(&self) -> Vec<u8> {
        let mut w = Escritor(Vec::with_capacity(1 << 20));
        w.0.extend_from_slice(MAGIA);
        w.u32(VERSION);
        w.texto(&self.firma());
        for p in &self.proveedores {
            escribir_proveedor(&mut w, p);
        }
        w.0
    }

    /// Carga el estado desde bytes. Si algo no cuadra, no cambia nada y devuelve `false`.
    pub(crate) fn deserializar_cache(&mut self, b: &[u8]) -> bool {
        let mut r = Lector { b, i: 0 };
        let mut nuevos = self.proveedores.clone();
        let ok = (|| {
            if r.tomar(8)? != MAGIA || r.u32()? != VERSION || r.texto()? != self.firma() {
                return None;
            }
            for p in nuevos.iter_mut() {
                leer_proveedor(&mut r, p)?;
            }
            (r.i == b.len()).then_some(())
        })()
        .is_some();
        if ok {
            self.proveedores = nuevos;
        }
        ok
    }

    pub(crate) fn cargar_cache(&mut self) {
        if let Ok(b) = std::fs::read(self.ruta_cache()) {
            self.deserializar_cache(&b);
        }
    }

    /// Guarda en un temporal y lo renombra (nunca deja la caché a medias). Los errores se ignoran.
    pub(crate) fn guardar_cache(&self) {
        let ruta = self.ruta_cache().to_path_buf();
        let datos = self.serializar_cache();
        let _ = (|| -> std::io::Result<()> {
            if let Some(d) = ruta.parent() {
                std::fs::create_dir_all(d)?;
            }
            let mut tmp = ruta.clone().into_os_string();
            tmp.push(".tmp");
            std::fs::write(&tmp, &datos)?;
            std::fs::rename(&tmp, &ruta)
        })();
    }
}
