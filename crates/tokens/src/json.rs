//! Lector JSON mínimo: recorre los bytes sin crear objetos, salta valores y extrae solo los campos
//! pedidos. Las posiciones que devuelve apuntan al primer byte del valor.

use crate::hora::{dias_del_mes, dias_desde_civil, SEG_DIA};

/// Base y primo de FNV-1a de 64 bits.
pub const FNV_BASE: u64 = 14_695_981_039_346_656_037;
pub const FNV_PRIMO: u64 = 1_099_511_628_211;

/// Escáner sobre `b[..n]`. Leer en `n` o más allá devuelve 0 (como el byte centinela del C#).
#[derive(Clone, Copy)]
pub struct Json<'a> {
    b: &'a [u8],
    n: usize,
}

impl<'a> Json<'a> {
    pub fn nuevo(b: &'a [u8]) -> Json<'a> {
        Json { b, n: b.len() }
    }

    /// Byte en `i`, o 0 si no hay valor o está fuera.
    #[inline]
    pub fn byte(&self, i: Option<usize>) -> u8 {
        match i {
            Some(i) if i < self.n => self.b[i],
            _ => 0,
        }
    }

    /// Salta espacios (y los bytes de una marca BOM).
    pub fn ws(&self, mut i: usize) -> usize {
        while i < self.n {
            match self.b[i] {
                b' ' | b'\t' | b'\r' | b'\n' | 0xEF | 0xBB | 0xBF => i += 1,
                _ => break,
            }
        }
        i
    }

    fn saltar_texto(&self, mut i: usize) -> usize {
        i += 1;
        while i < self.n {
            let c = self.b[i];
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == b'"' {
                return i + 1;
            }
            i += 1;
        }
        self.n
    }

    fn saltar_valor(&self, mut i: usize) -> usize {
        if i >= self.n {
            return self.n;
        }
        let c = self.b[i];
        if c == b'"' {
            return self.saltar_texto(i);
        }
        if c == b'{' || c == b'[' {
            let mut prof = 0i32;
            while i < self.n {
                let c = self.b[i];
                if c == b'"' {
                    i = self.saltar_texto(i);
                    continue;
                }
                if c == b'{' || c == b'[' {
                    prof += 1;
                } else if c == b'}' || c == b']' {
                    prof -= 1;
                    if prof == 0 {
                        return i + 1;
                    }
                }
                i += 1;
            }
            return self.n;
        }
        while i < self.n {
            match self.b[i] {
                b',' | b'}' | b']' | b' ' | b'\r' | b'\n' | b'\t' => break,
                _ => i += 1,
            }
        }
        i
    }

    /// Busca en el objeto que empieza en `obj` las claves pedidas (primera aparición de cada una).
    pub fn claves<const N: usize>(&self, obj: Option<usize>, claves: [&[u8]; N]) -> [Option<usize>; N] {
        let mut res = [None; N];
        let Some(obj) = obj else { return res };
        if obj >= self.n || self.b[obj] != b'{' {
            return res;
        }
        let mut i = obj + 1;
        let mut halladas = 0;
        while i < self.n {
            i = self.ws(i);
            if i >= self.n || self.b[i] != b'"' {
                break;
            }
            let ks = i + 1;
            i = self.saltar_texto(i);
            let ke = i - 1;
            i = self.ws(i);
            if i >= self.n || self.b[i] != b':' {
                break;
            }
            i = self.ws(i + 1);
            for k in 0..N {
                if res[k].is_some() {
                    continue;
                }
                let c = claves[k];
                if ke < ks || ke - ks != c.len() {
                    continue;
                }
                if &self.b[ks..ke] == c {
                    res[k] = Some(i);
                    halladas += 1;
                    break;
                }
            }
            if halladas == N {
                break;
            }
            i = self.saltar_valor(i);
            i = self.ws(i);
            if i < self.n && self.b[i] == b',' {
                i += 1;
            }
        }
        res
    }

    /// ¿Hay en `at` exactamente el texto `v` entre comillas?
    pub fn es_texto(&self, at: Option<usize>, v: &str) -> bool {
        let Some(at) = at else { return false };
        let v = v.as_bytes();
        if self.byte(Some(at)) != b'"' {
            return false;
        }
        if at + v.len() + 1 >= self.n || self.b[at + v.len() + 1] != b'"' {
            return false;
        }
        &self.b[at + 1..at + 1 + v.len()] == v
    }

    /// Texto en `at` (sin interpretar los escapes, como el C#).
    pub fn texto(&self, at: Option<usize>) -> Option<String> {
        let at = at?;
        if at >= self.n || self.b[at] != b'"' {
            return None;
        }
        let e = self.saltar_texto(at);
        let largo = e.saturating_sub(at + 2);
        Some(String::from_utf8_lossy(&self.b[at + 1..at + 1 + largo]).into_owned())
    }

    /// Entero no negativo en `at` (0 si falta, si es negativo o si tiene más de 15 cifras).
    pub fn entero(&self, at: Option<usize>) -> i64 {
        let Some(at) = at else { return 0 };
        let mut v = 0i64;
        let mut i = at;
        while i < self.n && self.b[i].is_ascii_digit() {
            if i - at >= 15 {
                return 0;
            }
            v = v * 10 + (self.b[i] - b'0') as i64;
            i += 1;
        }
        v
    }

    /// Número con decimales en `at` (0 si no se puede leer).
    pub fn decimal(&self, at: Option<usize>) -> f64 {
        let Some(at) = at else { return 0.0 };
        if at >= self.n {
            return 0.0;
        }
        let e = self.saltar_valor(at);
        std::str::from_utf8(&self.b[at..e]).ok().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0)
    }

    /// Fecha ISO 8601 `"aaaa-mm-ddThh:mm:ss[.fff]..."` leída como UTC; devuelve segundos Unix.
    pub fn hora(&self, at: Option<usize>) -> Option<i64> {
        let at = at?;
        if at + 20 > self.n || self.b[at] != b'"' {
            return None;
        }
        let p = at + 1;
        let a = self.cifras(p, 4)?;
        let mo = self.cifras(p + 5, 2)? as u32;
        let d = self.cifras(p + 8, 2)? as u32;
        let h = self.cifras(p + 11, 2)?;
        let mi = self.cifras(p + 14, 2)?;
        let s = self.cifras(p + 17, 2)?;
        if !(1..=9999).contains(&a) || !(1..=12).contains(&mo) || d < 1 || d > dias_del_mes(a, mo) || h > 23 || mi > 59 || s > 59 {
            return None;
        }
        Some(dias_desde_civil(a, mo, d) * SEG_DIA + h * 3600 + mi * 60 + s)
    }

    fn cifras(&self, p: usize, largo: usize) -> Option<i64> {
        let mut v = 0i64;
        for i in 0..largo {
            let c = self.b[p + i];
            if !c.is_ascii_digit() {
                return None;
            }
            v = v * 10 + (c - b'0') as i64;
        }
        Some(v)
    }

    /// FNV-1a de los bytes crudos de dos valores, separados por 0xFF (identifica un evento).
    pub fn hash(&self, a: Option<usize>, b: Option<usize>) -> i64 {
        let mut h = self.mezclar(FNV_BASE, a);
        h ^= 0xFF;
        h = h.wrapping_mul(FNV_PRIMO);
        self.mezclar(h, b) as i64
    }

    fn mezclar(&self, mut h: u64, at: Option<usize>) -> u64 {
        let Some(at) = at else { return h };
        let e = self.saltar_valor(at);
        for &c in &self.b[at.min(e)..e] {
            h ^= c as u64;
            h = h.wrapping_mul(FNV_PRIMO);
        }
        h
    }
}

/// FNV-1a de un texto recorrido en unidades UTF-16 (como `Json.HashStr` del C#).
pub fn hash_texto(s: &str) -> i64 {
    let mut h = FNV_BASE;
    for c in s.encode_utf16() {
        h ^= c as u64;
        h = h.wrapping_mul(FNV_PRIMO);
    }
    h as i64
}

/// Posición de `aguja` en `pajar`.
pub fn buscar(pajar: &[u8], aguja: &[u8]) -> Option<usize> {
    if aguja.is_empty() || pajar.len() < aguja.len() {
        return None;
    }
    let primero = aguja[0];
    (0..=pajar.len() - aguja.len()).find(|&i| pajar[i] == primero && &pajar[i..i + aguja.len()] == aguja)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn claves_y_valores() {
        let t = br#"{"a" : 1, "b":{"x":[1,{"y":"}"}],"c":"no"}, "c" : "hola", "d":-5, "e":12.5e1, "c":"otra"}"#;
        let j = Json::nuevo(t);
        let r = j.claves(Some(j.ws(0)), [b"c", b"b", b"d", b"zz", b"e"]);
        assert!(j.es_texto(r[0], "hola"));
        assert!(!j.es_texto(r[0], "hol"));
        assert_eq!(j.texto(r[0]).as_deref(), Some("hola"));
        assert_eq!(j.byte(r[1]), b'{');
        let x = j.claves(r[1], [b"c"]);
        assert_eq!(j.texto(x[0]).as_deref(), Some("no"));
        assert_eq!(j.entero(r[2]), 0); // negativo: no se admite
        assert_eq!(r[3], None);
        assert_eq!(j.decimal(r[4]), 125.0);
        assert_eq!(j.texto(None), None);
        assert_eq!(j.byte(None), 0);
    }

    #[test]
    fn enteros_largos_y_escapes() {
        let j = Json::nuevo(br#"{"n":123456789012345,"m":1234567890123456,"s":"a\"b"}"#);
        let r = j.claves(Some(0), [b"n", b"m", b"s"]);
        assert_eq!(j.entero(r[0]), 123_456_789_012_345);
        assert_eq!(j.entero(r[1]), 0);
        assert_eq!(j.texto(r[2]).as_deref(), Some("a\\\"b"));
    }

    #[test]
    fn objetos_truncados_no_fallan() {
        for t in [&b"{"[..], b"{\"a", b"{\"a\":", b"{\"a\":\"x", b"{\"a\":{\"b\":[", b"", b"[1,2]"] {
            let j = Json::nuevo(t);
            let r = j.claves(Some(j.ws(0)), [b"a", b"b"]);
            let _ = (j.texto(r[0]), j.entero(r[0]), j.decimal(r[0]), j.hora(r[0]), j.hash(r[0], r[1]));
        }
        let j = Json::nuevo(b"{\"a\":\"x");
        let r = j.claves(Some(0), [b"a"]);
        assert_eq!(j.texto(r[0]).as_deref(), Some(""));
    }

    #[test]
    fn horas() {
        let j = Json::nuevo(br#"{"t":"2026-12-11T10:20:30.123Z","u":"2026-02-30T00:00:00Z","v":"1970-01-01T00:00:01"}"#);
        let r = j.claves(Some(0), [b"t", b"u", b"v"]);
        assert_eq!(j.hora(r[0]), Some(dias_desde_civil(2026, 12, 11) * 86_400 + 37_230));
        assert_eq!(j.hora(r[1]), None);
        assert_eq!(j.hora(r[2]), Some(1));
        let corto = Json::nuevo(br#"{"t":"2026-12-11"}"#);
        assert_eq!(corto.hora(corto.claves(Some(0), [b"t"])[0]), None);
    }

    #[test]
    fn hash_estable() {
        let j = Json::nuevo(br#"{"id":"msg_1","req":"r1","otro":"msg_1"}"#);
        let r = j.claves(Some(0), [b"id", b"req", b"otro"]);
        assert_eq!(j.hash(r[0], r[1]), j.hash(r[2], r[1]));
        assert_ne!(j.hash(r[0], r[1]), j.hash(r[1], r[0]));
        assert_eq!(hash_texto(""), FNV_BASE as i64);
        assert_eq!(buscar(b"xx\"role\":\"assistant\"", b"\"role\""), Some(2));
    }
}
