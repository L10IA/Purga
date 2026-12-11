//! Datos inventados para capturas (C#: `Engine.LoadDemo`). Usa el mismo generador aleatorio que
//! `System.Random` de .NET para que las gráficas salgan iguales que en Tokenmeter.

use crate::hora::{ahora_unix, Zona};
use crate::vista::{Limite, Tipo, Tot, Vista, VistaCuenta, VistaGrupo};

/// `System.Random` de .NET Framework (generador sustractivo de Knuth).
struct AzarNet {
    sem: [i32; 56],
    a: usize,
    b: usize,
}

impl AzarNet {
    const MBIG: i32 = i32::MAX;
    const MSEED: i32 = 161_803_398;

    fn nuevo(semilla: i32) -> AzarNet {
        let mut sem = [0i32; 56];
        let resta = if semilla == i32::MIN { i32::MAX } else { semilla.abs() };
        let mut mj = Self::MSEED - resta;
        sem[55] = mj;
        let mut mk = 1i32;
        for i in 1..55 {
            let ii = (21 * i) % 55;
            sem[ii] = mk;
            mk = mj - mk;
            if mk < 0 {
                mk += Self::MBIG;
            }
            mj = sem[ii];
        }
        for _ in 1..5 {
            for i in 1..56 {
                sem[i] = sem[i].wrapping_sub(sem[1 + (i + 30) % 55]);
                if sem[i] < 0 {
                    sem[i] += Self::MBIG;
                }
            }
        }
        AzarNet { sem, a: 0, b: 21 }
    }

    fn muestra(&mut self) -> f64 {
        self.a += 1;
        if self.a >= 56 {
            self.a = 1;
        }
        self.b += 1;
        if self.b >= 56 {
            self.b = 1;
        }
        let mut r = self.sem[self.a].wrapping_sub(self.sem[self.b]);
        if r == Self::MBIG {
            r -= 1;
        }
        if r < 0 {
            r += Self::MBIG;
        }
        self.sem[self.a] = r;
        r as f64 * (1.0 / Self::MBIG as f64)
    }

    fn siguiente(&mut self, max: i32) -> i32 {
        (self.muestra() * max as f64) as i32
    }
}

#[allow(clippy::too_many_arguments)]
fn fila(t: Tipo, nombre: &str, modelo: &str, hoy: i64, d7: i64, max: i64, ultimo: i64, p1: Option<Limite>, p2: Option<Limite>, semilla: i32, ahora: i64) -> VistaCuenta {
    let mut v = VistaCuenta::nueva(t, format!("{}|{}", t as i32, nombre), nombre.to_string());
    v.modelo_top = Some(modelo.to_string());
    v.d7 = d7;
    v.d30 = d7 * 4 + max;
    v.max30 = max;
    v.ultimo_evento = ultimo;
    v.primario = p1;
    v.secundario = p2;
    v.plan = (t == Tipo::Codex).then(|| if nombre.ends_with("Pro") { "pro" } else { "plus" }.to_string());
    v.hoy = Tot { entrada: hoy / 60, cache_leida: hoy * 9 / 10, cache_escrita: hoy / 40, salida: hoy - hoy / 60 - hoy * 9 / 10 - hoy / 40 };
    let mut az = AzarNet::nuevo(semilla);
    for i in 0..13 {
        v.spark[i] = if az.siguiente(4) == 0 { 0 } else { (max as f64 * (0.15 + 0.85 * az.muestra())) as i64 };
    }
    v.spark[13] = hoy;
    v.rec_5h = max * 2 / 3;
    v.bloque = hoy / 2;
    v.fin_bloque = ahora + 3600 + semilla as i64 * 1700;
    v.rec_semana = d7 * 4 / 3;
    v
}

/// Vista con datos inventados.
pub fn vista_demo() -> Vista {
    let ahora = ahora_unix();
    let lim = |pct: f64, reinicio: i64| Some(Limite { pct, ventana_min: 0, reinicio });
    let c = vec![
        fila(Tipo::Claude, "Personal", "claude-sonnet-4-5", 101_400_000, 912_400_000, 214_000_000, ahora - 30, lim(36.0, ahora + 9000), lim(21.0, ahora + 400_000), 1, ahora),
        fila(Tipo::Claude, "Trabajo", "claude-opus-4-1", 38_200_000, 455_000_000, 120_000_000, ahora - 7200, None, None, 2, ahora),
    ];
    let x = vec![
        fila(Tipo::Codex, "ChatGPT Plus", "gpt-5-codex", 15_400_000, 241_000_000, 61_000_000, ahora - 1500, lim(42.0, ahora + 7980), lim(18.0, ahora + 357_000), 3, ahora),
        fila(Tipo::Codex, "ChatGPT Pro", "gpt-5", 4_100_000, 96_000_000, 30_000_000, ahora - 86_000, lim(0.0, ahora - 10), lim(63.0, ahora + 192_000), 4, ahora),
    ];
    let a = vec![
        fila(Tipo::Antigravity, "Personal", "gemini-3-pro", 22_800_000, 188_000_000, 52_000_000, ahora - 600, None, None, 5, ahora),
        fila(Tipo::Antigravity, "Estudio", "gemini-3-flash", 0, 34_000_000, 18_000_000, ahora - 300_000, None, None, 6, ahora),
    ];
    let mut v = Vista { grupos: vec![], actualizado: Zona::actual().fecha_local(ahora), actualizado_unix: ahora, hoy: 0 };
    for (t, nombre, filas) in [(Tipo::Claude, "Claude Code", c), (Tipo::Codex, "ChatGPT · Codex", x), (Tipo::Antigravity, "Antigravity", a)] {
        let hoy = filas.iter().map(|r| r.hoy.total()).sum();
        v.hoy += hoy;
        v.grupos.push(VistaGrupo { tipo: t, nombre: nombre.to_string(), filas, hoy });
    }
    v
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn azar_como_net() {
        // Valores de `new System.Random(1)`: Next(100) x3 = 24, 11, 46.
        let mut a = AzarNet::nuevo(1);
        assert_eq!([a.siguiente(100), a.siguiente(100), a.siguiente(100)], [24, 11, 46]);
    }

    #[test]
    fn demo_completa() {
        let v = vista_demo();
        assert_eq!(v.grupos.len(), 3);
        assert!(v.grupos.iter().all(|g| g.filas.len() == 2));
        assert_eq!(v.hoy, v.grupos.iter().map(|g| g.hoy).sum::<i64>());
        assert_eq!(v.grupos[1].filas[1].plan.as_deref(), Some("pro"));
    }
}
