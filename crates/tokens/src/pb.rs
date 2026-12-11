//! Lector protobuf mínimo (solo lo que necesitan los metadatos de Antigravity).

use crate::json::{FNV_BASE, FNV_PRIMO};

/// Mensaje protobuf sobre un trozo de bytes.
#[derive(Clone, Copy)]
pub struct Pb<'a> {
    b: &'a [u8],
}

enum Campo<'a> {
    Varint(u64),
    Bytes(Pb<'a>),
}

fn varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    let mut desplaz = 0u32;
    while *i < b.len() && desplaz < 64 {
        let x = b[*i];
        *i += 1;
        v |= ((x & 0x7f) as u64) << desplaz;
        if x < 0x80 {
            return Some(v);
        }
        desplaz += 7;
    }
    None
}

impl<'a> Pb<'a> {
    pub fn nuevo(b: &'a [u8]) -> Pb<'a> {
        Pb { b }
    }

    /// Primera aparición del campo `num` que sea varint o de longitud (los fijos de 32/64 bits se saltan).
    fn campo(&self, num: i32) -> Option<Campo<'a>> {
        let b = self.b;
        let mut i = 0usize;
        while i < b.len() {
            let clave = varint(b, &mut i)?;
            let f = (clave >> 3) as i32;
            let wt = (clave & 7) as i32;
            if f == 0 {
                return None;
            }
            match wt {
                0 => {
                    let v = varint(b, &mut i)?;
                    if f == num {
                        return Some(Campo::Varint(v));
                    }
                }
                1 => i = i.saturating_add(8),
                5 => i = i.saturating_add(4),
                2 => {
                    let l = varint(b, &mut i)?;
                    if l > (b.len() - i) as u64 {
                        return None;
                    }
                    let l = l as usize;
                    if f == num {
                        return Some(Campo::Bytes(Pb { b: &b[i..i + l] }));
                    }
                    i += l;
                }
                _ => return None,
            }
        }
        None
    }

    /// Valor varint del campo (0 si falta o no es varint).
    pub fn entero(&self, num: i32) -> i64 {
        match self.campo(num) {
            Some(Campo::Varint(v)) => v as i64,
            _ => 0,
        }
    }

    /// Submensaje (o bytes) del campo.
    pub fn sub(&self, num: i32) -> Option<Pb<'a>> {
        match self.campo(num) {
            Some(Campo::Bytes(s)) => Some(s),
            _ => None,
        }
    }

    /// Texto UTF-8 del campo.
    pub fn texto(&self, num: i32) -> Option<String> {
        self.sub(num).map(|s| String::from_utf8_lossy(s.b).into_owned())
    }

    /// FNV-1a de los bytes del mensaje.
    pub fn hash(&self) -> i64 {
        let mut h = FNV_BASE;
        for &c in self.b {
            h ^= c as u64;
            h = h.wrapping_mul(FNV_PRIMO);
        }
        h as i64
    }
}

/// Escritura mínima de protobuf para las pruebas.
#[cfg(test)]
pub mod escribir {
    pub fn varint(o: &mut Vec<u8>, mut v: u64) {
        while v >= 0x80 {
            o.push((v as u8) | 0x80);
            v >>= 7;
        }
        o.push(v as u8);
    }
    pub fn entero(o: &mut Vec<u8>, campo: u64, v: u64) {
        varint(o, campo << 3);
        varint(o, v);
    }
    pub fn bytes(o: &mut Vec<u8>, campo: u64, b: &[u8]) {
        varint(o, campo << 3 | 2);
        varint(o, b.len() as u64);
        o.extend_from_slice(b);
    }
}

#[cfg(test)]
mod pruebas {
    use super::escribir::{bytes, entero, varint};
    use super::*;

    #[test]
    fn lee_campos() {
        let mut uso = vec![];
        entero(&mut uso, 1, 312);
        entero(&mut uso, 2, 1_000_000);
        entero(&mut uso, 3, 50);
        bytes(&mut uso, 7, b"resp-1");
        let mut t = vec![];
        entero(&mut t, 1, 1_797_000_000);
        let mut m = vec![];
        // un fijo de 64 bits con el mismo número de campo que se busca: se salta
        varint(&mut m, 2 << 3 | 1);
        m.extend_from_slice(&[0; 8]);
        bytes(&mut m, 1, &t);
        entero(&mut m, 2, 9);
        bytes(&mut m, 9, &uso);
        let p = Pb::nuevo(&m);
        assert_eq!(p.entero(2), 9);
        let u = p.sub(9).expect("uso");
        assert_eq!(u.entero(1), 312);
        assert_eq!(u.entero(2), 1_000_000);
        assert_eq!(u.entero(5), 0);
        assert_eq!(u.texto(7).as_deref(), Some("resp-1"));
        assert_eq!(p.sub(1).map(|t| t.entero(1)), Some(1_797_000_000));
        assert!(p.sub(2).is_none()); // es varint, no submensaje
        assert_eq!(u.sub(7).map(|r| r.hash()), Pb::nuevo(b"resp-1").hash().into());
    }

    #[test]
    fn datos_rotos() {
        let p = Pb::nuevo(&[0x4a, 0x7f, 1, 2]); // campo 9 con longitud mayor que lo que queda
        assert!(p.sub(9).is_none());
        let p = Pb::nuevo(&[0x80, 0x80]); // varint sin terminar
        assert_eq!(p.entero(1), 0);
        let p = Pb::nuevo(&[0x0b, 1]); // tipo 3 (grupo): no se admite
        assert_eq!(p.entero(1), 0);
        assert!(Pb::nuevo(&[]).sub(1).is_none());
    }
}
