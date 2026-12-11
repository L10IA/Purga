//! Memoria gráfica y uso de los motores de GPU, por proceso y por tarjeta, con contadores PDH.

use std::collections::HashMap;

use windows_sys::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
};

const PDH_MORE_DATA: u32 = 0x8000_07D2;
const PDH_FMT_NOCAP100: u32 = 0x0000_8000;

pub(crate) struct Muestreador {
    consulta: isize,
    c_ded: isize,
    c_comp: isize,
    c_motor: isize,
    c_ad_ded: isize,
    c_ad_comp: isize,
    buf: Vec<u64>,
    pub disponible: bool,
    pub ded: HashMap<u32, u64>,
    pub comp: HashMap<u32, u64>,
    pub uso: HashMap<u32, f32>,
    pub ad_ded: HashMap<u64, u64>,
    pub ad_comp: HashMap<u64, u64>,
    pub ad_uso: HashMap<u64, f32>,
    pub uso_total: f32,
    tipos: HashMap<Vec<u16>, u16>,
    por_pid: HashMap<(u32, u16), f64>,
    por_luid: HashMap<(u64, u16), f64>,
}

fn wz(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

impl Muestreador {
    pub fn nuevo() -> Self {
        let mut m = Muestreador {
            consulta: 0,
            c_ded: 0,
            c_comp: 0,
            c_motor: 0,
            c_ad_ded: 0,
            c_ad_comp: 0,
            buf: vec![0u64; 256 * 1024 / 8],
            disponible: false,
            ded: HashMap::new(),
            comp: HashMap::new(),
            uso: HashMap::new(),
            ad_ded: HashMap::new(),
            ad_comp: HashMap::new(),
            ad_uso: HashMap::new(),
            uso_total: 0.0,
            tipos: HashMap::new(),
            por_pid: HashMap::new(),
            por_luid: HashMap::new(),
        };
        let mut q = 0isize;
        // SAFETY: origen nulo = datos en vivo; `q` recibe el identificador.
        if unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut q) } != 0 {
            return m;
        }
        m.consulta = q;
        m.c_ded = m.anadir("\\GPU Process Memory(*)\\Dedicated Usage");
        m.c_comp = m.anadir("\\GPU Process Memory(*)\\Shared Usage");
        m.c_motor = m.anadir("\\GPU Engine(*)\\Utilization Percentage");
        m.c_ad_ded = m.anadir("\\GPU Adapter Memory(*)\\Dedicated Usage");
        m.c_ad_comp = m.anadir("\\GPU Adapter Memory(*)\\Shared Usage");
        m.disponible = m.c_ded != 0;
        // Primera muestra: los porcentajes necesitan dos.
        // SAFETY: consulta abierta arriba.
        unsafe { PdhCollectQueryData(q) };
        m
    }

    fn anadir(&self, ruta: &str) -> isize {
        let r = wz(ruta);
        let mut c = 0isize;
        // SAFETY: consulta válida y ruta terminada en cero.
        if unsafe { PdhAddEnglishCounterW(self.consulta, r.as_ptr(), 0, &mut c) } == 0 {
            c
        } else {
            0
        }
    }

    pub fn muestrear(&mut self) {
        // SAFETY: consulta válida (o 0, que PDH rechaza).
        if self.consulta == 0 || unsafe { PdhCollectQueryData(self.consulta) } != 0 {
            return;
        }
        let (mut ded, mut comp) = (std::mem::take(&mut self.ded), std::mem::take(&mut self.comp));
        self.leer_por_pid(self.c_ded, &mut ded);
        self.leer_por_pid(self.c_comp, &mut comp);
        self.ded = ded;
        self.comp = comp;
        self.leer_motores();
        let (mut ad, mut ac) = (std::mem::take(&mut self.ad_ded), std::mem::take(&mut self.ad_comp));
        self.leer_adaptadores(self.c_ad_ded, &mut ad);
        self.leer_adaptadores(self.c_ad_comp, &mut ac);
        self.ad_ded = ad;
        self.ad_comp = ac;
    }

    /// Lee el contador en el búfer y llama a `f(nombre, valor)` por cada instancia válida.
    fn recorrer(&mut self, contador: isize, mut f: impl FnMut(&[u16], f64)) {
        if contador == 0 {
            return;
        }
        let mut cuenta = 0u32;
        let mut ok = false;
        for _ in 0..4 {
            let mut tam = (self.buf.len() * 8) as u32;
            // SAFETY: búfer propio con su tamaño en bytes.
            let st = unsafe {
                PdhGetFormattedCounterArrayW(contador, PDH_FMT_DOUBLE | PDH_FMT_NOCAP100, &mut tam, &mut cuenta, self.buf.as_mut_ptr().cast())
            };
            if st == 0 {
                ok = true;
                break;
            }
            if st != PDH_MORE_DATA {
                return;
            }
            let nuevo = (tam as usize).max(self.buf.len() * 8) + 32768;
            self.buf = vec![0u64; nuevo.div_ceil(8)];
        }
        if !ok {
            return;
        }
        let max = self.buf.len() * 8 / size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        // SAFETY: PDH escribió `cuenta` elementos al principio del búfer (alineado a 8).
        let items = unsafe { std::slice::from_raw_parts(self.buf.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(), (cuenta as usize).min(max)) };
        let inicio = self.buf.as_ptr() as usize;
        let fin = inicio + self.buf.len() * 8;
        for it in items {
            let estado = it.FmtValue.CStatus;
            if estado != 0 && estado != 1 {
                continue; // ni PDH_CSTATUS_VALID_DATA ni NEW_DATA
            }
            let p = it.szName as usize;
            if p < inicio || p >= fin {
                continue;
            }
            // Los nombres van dentro del mismo búfer: se leen hasta el cero sin salirse de él.
            let disp = (fin - p) / 2;
            // SAFETY: `disp` caracteres caben entre `p` y el final del búfer.
            let s = unsafe { std::slice::from_raw_parts(p as *const u16, disp) };
            let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
            // SAFETY: con PDH_FMT_DOUBLE el valor es doubleValue.
            let v = unsafe { it.FmtValue.Anonymous.doubleValue };
            f(&s[..n], v);
        }
    }

    fn leer_por_pid(&mut self, contador: isize, dst: &mut HashMap<u32, u64>) {
        dst.clear();
        self.recorrer(contador, |n, v| {
            if v < 1.0 {
                return;
            }
            if let Some(pid) = analizar(n).pid.filter(|&p| p > 0) {
                *dst.entry(pid).or_insert(0) += v as u64;
            }
        });
    }

    fn leer_motores(&mut self) {
        let (mut tipos, mut por_pid, mut por_luid) =
            (std::mem::take(&mut self.tipos), std::mem::take(&mut self.por_pid), std::mem::take(&mut self.por_luid));
        por_pid.clear();
        por_luid.clear();
        self.recorrer(self.c_motor, |n, v| {
            if v <= 0.001 {
                return;
            }
            let i = analizar(n);
            let Some(pid) = i.pid else { return };
            let tipo = i.tipo.unwrap_or(&[]);
            let id = match tipos.get(tipo) {
                Some(&id) => id,
                None => {
                    let id = tipos.len() as u16;
                    tipos.insert(tipo.to_vec(), id);
                    id
                }
            };
            *por_pid.entry((pid, id)).or_insert(0.0) += v;
            if let Some(l) = i.luid {
                *por_luid.entry((l, id)).or_insert(0.0) += v;
            }
        });
        self.uso.clear();
        for (&(pid, _), &v) in &por_pid {
            let e = self.uso.entry(pid).or_insert(0.0);
            *e = e.max(v.min(100.0) as f32);
        }
        self.ad_uso.clear();
        self.uso_total = 0.0;
        for (&(luid, _), &v) in &por_luid {
            let v = v.min(100.0) as f32;
            let e = self.ad_uso.entry(luid).or_insert(0.0);
            *e = e.max(v);
            self.uso_total = self.uso_total.max(v);
        }
        self.tipos = tipos;
        self.por_pid = por_pid;
        self.por_luid = por_luid;
    }

    fn leer_adaptadores(&mut self, contador: isize, dst: &mut HashMap<u64, u64>) {
        dst.clear();
        self.recorrer(contador, |n, v| {
            if let Some(l) = analizar(n).luid {
                *dst.entry(l).or_insert(0) += v.max(0.0) as u64;
            }
        });
    }
}

impl Drop for Muestreador {
    fn drop(&mut self) {
        if self.consulta != 0 {
            // SAFETY: consulta abierta por `nuevo`; cierra también sus contadores.
            unsafe { PdhCloseQuery(self.consulta) };
        }
    }
}

// ------------------------------------------------------------------ nombres de instancia

/// Partes de un nombre de instancia de los contadores de GPU, p. ej.
/// `pid_1234_luid_0x00000000_0x0000D1E5_phys_0_eng_3_engtype_3D`.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Instancia<'a> {
    pub pid: Option<u32>,
    /// LUID de la tarjeta: alto << 32 | bajo.
    pub luid: Option<u64>,
    pub fis: Option<u32>,
    pub motor: Option<u32>,
    /// Lo que sigue a «engtype_» («3D», «Copy», «Compute_0»…).
    pub tipo: Option<&'a [u16]>,
}

fn buscar(s: &[u16], patron: &str) -> Option<usize> {
    let p: Vec<u16> = patron.encode_utf16().collect();
    s.windows(p.len()).position(|w| w.iter().zip(&p).all(|(a, b)| (*a | 0x20) == (*b | 0x20)))
}

fn decimal(s: &[u16]) -> Option<u32> {
    let mut v: u32 = 0;
    let mut n = 0;
    for &c in s.iter().take(10) {
        if !(b'0' as u16..=b'9' as u16).contains(&c) {
            break;
        }
        v = v.checked_mul(10)?.checked_add((c - b'0' as u16) as u32)?;
        n += 1;
    }
    (n > 0).then_some(v)
}

fn hexa(s: &[u16]) -> Option<u32> {
    if s.len() < 8 {
        return None;
    }
    let mut v = 0u32;
    for &c in &s[..8] {
        let d = char::from_u32(c as u32)?.to_digit(16)?;
        v = (v << 4) | d;
    }
    Some(v)
}

pub(crate) fn analizar(n: &[u16]) -> Instancia<'_> {
    let mut i = Instancia::default();
    if buscar(n, "pid_") == Some(0) {
        i.pid = decimal(&n[4..]);
    }
    if let Some(k) = buscar(n, "luid_0x") {
        let a = &n[k + 7..];
        if let (Some(alto), true) = (hexa(a), a.len() >= 18) {
            if buscar(&a[8..], "_0x") == Some(0) {
                i.luid = hexa(&a[11..]).map(|bajo| ((alto as u64) << 32) | bajo as u64);
            }
        }
    }
    if let Some(k) = buscar(n, "phys_") {
        i.fis = decimal(&n[k + 5..]);
    }
    if let Some(k) = buscar(n, "engtype_") {
        i.tipo = Some(&n[k + 8..]);
        if let Some(e) = buscar(&n[..k], "_eng_") {
            i.motor = decimal(&n[e + 5..]);
        }
    }
    i
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn instancia_de_motor() {
        let n = u("pid_1234_luid_0x00000000_0x0000D1E5_phys_0_eng_3_engtype_3D");
        let i = analizar(&n);
        assert_eq!(i.pid, Some(1234));
        assert_eq!(i.luid, Some(0xD1E5));
        assert_eq!(i.fis, Some(0));
        assert_eq!(i.motor, Some(3));
        assert_eq!(i.tipo, Some(&u("3D")[..]));
    }

    #[test]
    fn instancia_de_memoria_de_proceso() {
        let n = u("pid_98765_luid_0x00000001_0x0000ABCD_phys_1");
        let i = analizar(&n);
        assert_eq!(i.pid, Some(98765));
        assert_eq!(i.luid, Some((1 << 32) | 0xABCD));
        assert_eq!(i.fis, Some(1));
        assert_eq!(i.tipo, None);
    }

    #[test]
    fn instancia_de_adaptador_y_raras() {
        let n = u("luid_0x00000000_0x0001f2e3_phys_0");
        let i = analizar(&n);
        assert_eq!(i.pid, None);
        assert_eq!(i.luid, Some(0x1F2E3));
        let n = u("pid_7_luid_0x00000000_0x0000D1E5_phys_0_eng_12_engtype_Compute_1");
        assert_eq!(analizar(&n).tipo, Some(&u("Compute_1")[..]));
        assert_eq!(analizar(&n).motor, Some(12));
        assert_eq!(analizar(&u("_Total")), Instancia::default());
        assert_eq!(analizar(&u("pid_x_luid_0x0")).pid, None);
        assert_eq!(analizar(&u("pid_1_luid_0x0000")).luid, None);
    }
}
