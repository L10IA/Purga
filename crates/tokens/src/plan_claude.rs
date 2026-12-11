//! Límites reales del plan de Claude (ventana de 5 h y semana).
//!
//! Claude Code no los escribe en sus registros: solo se los pasa a la barra de estado, en el campo
//! `rate_limits` del JSON de entrada. `purga-linea` hace de barra de estado, los guarda en
//! `~/.claude/purga/limites.txt` y el motor los aplica a la cuenta de Claude que tenga la sesión.
//! Va en `~/.claude` y no en `%LOCALAPPDATA%` porque la app de escritorio de Claude aísla lo que se
//! escribe en AppData y Purga no lo vería.

use std::path::{Path, PathBuf};

use crate::hora;
use crate::json::Json;
use crate::vista::Limite;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LimitesClaude {
    pub cinco_h: Option<Limite>,
    pub semana: Option<Limite>,
    /// Segundos Unix de la última vez que Claude Code los pasó.
    pub guardado: i64,
}

/// Carpeta de Purga dentro de la de Claude Code (`dir_claude` de la configuración).
pub fn carpeta(dir_claude: &Path) -> PathBuf {
    dir_claude.join("purga")
}

/// `~/.claude`, o `CLAUDE_CONFIG_DIR` si está puesta (igual que Claude Code).
pub fn dir_claude_usuario() -> PathBuf {
    if let Some(d) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(".claude")
}

fn ventana(j: &Json, at: Option<usize>, minutos: i32) -> Option<Limite> {
    if j.byte(at) != b'{' {
        return None;
    }
    let k = j.claves(at, [b"used_percentage", b"resets_at"]);
    k[0]?;
    Some(Limite { pct: j.decimal(k[0]), ventana_min: minutos, reinicio: j.entero(k[1]) })
}

/// Lee `rate_limits` del JSON que Claude Code pasa a la barra de estado: (5 h, semana).
pub fn de_linea_estado(b: &[u8]) -> (Option<Limite>, Option<Limite>) {
    let j = Json::nuevo(b);
    let rl = j.claves(Some(j.ws(0)), [b"rate_limits"])[0];
    if j.byte(rl) != b'{' {
        return (None, None);
    }
    let k = j.claves(rl, [b"five_hour", b"seven_day"]);
    (ventana(&j, k[0], 300), ventana(&j, k[1], 7 * 24 * 60))
}

/// Junta lo guardado con una lectura nueva. Una ventana que no venga se conserva: Claude Code la
/// quita cuando se reinicia, y la guardada ya tiene su hora de reinicio pasada (se ve al 0 %).
/// `None` si la lectura no trae ningún límite (al abrir una sesión, antes de la primera respuesta).
pub fn fusionar(antes: Option<LimitesClaude>, json: &[u8], ahora: i64) -> Option<LimitesClaude> {
    let (c, s) = de_linea_estado(json);
    if c.is_none() && s.is_none() {
        return None;
    }
    let antes = antes.unwrap_or_default();
    Some(LimitesClaude { cinco_h: c.or(antes.cinco_h), semana: s.or(antes.semana), guardado: ahora })
}

fn escribir_limite(s: &mut String, nombre: &str, l: &Option<Limite>) {
    if let Some(l) = l {
        s.push_str(&format!("{nombre}\t{}\t{}\r\n", l.pct, l.reinicio));
    }
}

pub fn a_texto(l: &LimitesClaude) -> String {
    let mut s = format!("guardado\t{}\r\n", l.guardado);
    escribir_limite(&mut s, "5h", &l.cinco_h);
    escribir_limite(&mut s, "semana", &l.semana);
    s
}

pub fn de_texto(t: &str) -> LimitesClaude {
    let mut l = LimitesClaude::default();
    for linea in t.lines() {
        let c: Vec<&str> = linea.trim().split('\t').collect();
        let entero = |i: usize| c.get(i).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
        let lim = |min: i32| -> Option<Limite> {
            let pct = c.get(1)?.parse::<f64>().ok()?;
            Some(Limite { pct, ventana_min: min, reinicio: entero(2) })
        };
        match c[0] {
            "guardado" => l.guardado = entero(1),
            "5h" => l.cinco_h = lim(300),
            "semana" => l.semana = lim(7 * 24 * 60),
            _ => {}
        }
    }
    l
}

/// Lo guardado en `carpeta`, si hay algo.
pub fn leer(carpeta: &Path) -> Option<LimitesClaude> {
    let t = std::fs::read_to_string(carpeta.join("limites.txt")).ok()?;
    let l = de_texto(&t);
    (l.cinco_h.is_some() || l.semana.is_some()).then_some(l)
}

/// Guarda los límites que trae `json` (la entrada de la barra de estado). Escribe en un temporal y
/// lo renombra, para que Purga nunca lea un archivo a medias. Devuelve si escribió algo.
pub fn guardar(carpeta: &Path, json: &[u8]) -> bool {
    let Some(l) = fusionar(leer(carpeta), json, hora::ahora_unix()) else { return false };
    if std::fs::create_dir_all(carpeta).is_err() {
        return false;
    }
    let tmp = carpeta.join("limites.tmp");
    std::fs::write(&tmp, a_texto(&l)).is_ok() && std::fs::rename(&tmp, carpeta.join("limites.txt")).is_ok()
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const LINEA: &str = r#"{"session_id":"x","model":{"display_name":"Opus"},"rate_limits":{"five_hour":{"used_percentage":23.5,"resets_at":1738425600},"seven_day":{"used_percentage":41.2,"resets_at":1738857600}}}"#;

    #[test]
    fn lee_rate_limits() {
        let (c, s) = de_linea_estado(LINEA.as_bytes());
        assert_eq!(c, Some(Limite { pct: 23.5, ventana_min: 300, reinicio: 1_738_425_600 }));
        assert_eq!(s, Some(Limite { pct: 41.2, ventana_min: 10_080, reinicio: 1_738_857_600 }));
        assert_eq!(de_linea_estado(br#"{"model":{}}"#), (None, None));
    }

    #[test]
    fn conserva_la_ventana_que_falta() {
        let antes = fusionar(None, LINEA.as_bytes(), 100).expect("hay límites");
        // La de 5 h se reinició y Claude Code ya no la manda: queda la guardada (caducada).
        let solo_semana = r#"{"rate_limits":{"seven_day":{"used_percentage":45,"resets_at":1738857600}}}"#;
        let l = fusionar(Some(antes), solo_semana.as_bytes(), 200).expect("hay límites");
        assert_eq!(l.cinco_h.map(|x| x.pct), Some(23.5));
        assert_eq!(l.semana.map(|x| x.pct), Some(45.0));
        assert_eq!(l.guardado, 200);
        // Sin límites (sesión recién abierta): no se toca lo guardado.
        assert_eq!(fusionar(Some(l), br#"{"rate_limits":{}}"#, 300), None);
    }

    #[test]
    fn ida_y_vuelta_por_texto() {
        let l = fusionar(None, LINEA.as_bytes(), 1_738_400_000).expect("hay límites");
        assert_eq!(de_texto(&a_texto(&l)), l);
    }

    #[test]
    fn guarda_y_lee_en_disco() {
        let dir = std::env::temp_dir().join(format!("purga-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!guardar(&dir, br#"{"model":{}}"#));
        assert_eq!(leer(&dir), None);
        assert!(guardar(&dir, LINEA.as_bytes()));
        assert_eq!(leer(&dir).and_then(|l| l.semana).map(|s| s.pct), Some(41.2));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
