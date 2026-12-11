//! Textos de números, porcentajes y tiempos del widget (los mismos que Tokenmeter).

/// Número abreviado («1,2 M») o exacto («1.234.567») según la opción «Números exactos».
pub fn num_corto(v: i64, exacto: bool) -> String {
    if exacto || v < 1000 {
        return dibujo::miles(v);
    }
    let d = v as f64;
    let (x, dec, suf) = if v < 1_000_000 {
        (d / 1e3, if d < 1e4 { 1 } else { 0 }, " k")
    } else if v < 1_000_000_000 {
        (d / 1e6, if d < 1e8 { 1 } else { 0 }, " M")
    } else {
        (d / 1e9, if d < 1e11 { 2 } else { 1 }, " mil M")
    };
    format!("{}{}", redondear(x, dec), suf)
}

/// Igual que el formato «0.0» de .NET: redondeo lejos de cero y coma decimal.
fn redondear(x: f64, dec: usize) -> String {
    let f = 10f64.powi(dec as i32);
    let r = (x * f).round() / f;
    format!("{:.*}", dec, r).replace('.', ",")
}

pub fn num(v: i64, exacto: bool) -> String {
    if exacto { dibujo::miles(v) } else { num_corto(v, false) }
}

pub fn pct(p: f64) -> String {
    if p > 0.0 && p < 1.0 {
        return "<1%".into();
    }
    format!("{}%", p.round() as i64)
}

pub fn lapso(secs: i64) -> String {
    let s = secs.max(0);
    let (d, h, m) = (s / 86400, (s % 86400) / 3600, (s % 3600) / 60);
    if d > 0 {
        format!("{d} d {h} h")
    } else if h > 0 {
        format!("{h} h {m} min")
    } else {
        format!("{} min", m.max(1))
    }
}

pub fn compacto(secs: i64) -> String {
    let s = secs.max(0);
    let (d, h, m) = (s / 86400, (s % 86400) / 3600, (s % 3600) / 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{} min", m.max(1))
    }
}

pub fn visto(ultimo: i64, ahora: i64) -> String {
    if ultimo <= 0 {
        return String::new();
    }
    let hace = ahora - ultimo;
    if hace < 120 { "en uso ahora".into() } else { format!("último uso hace {}", lapso(hace)) }
}

pub fn visto_corto(ultimo: i64, ahora: i64) -> String {
    if ultimo <= 0 {
        return String::new();
    }
    let hace = ahora - ultimo;
    if hace < 120 {
        return "ahora".into();
    }
    let t = if hace < 3600 {
        format!("{} min", hace / 60)
    } else if hace < 86400 {
        format!("{} h", hace / 3600)
    } else {
        format!("{} d", hace / 86400)
    };
    format!("hace {t}")
}

/// «claude-opus-5-5-20261101[1m]» → «opus-5-5».
pub fn modelo_corto(m: &str) -> String {
    let mut m = m.strip_prefix("claude-").unwrap_or(m);
    if let Some(i) = m.find('[') {
        if i > 0 {
            m = &m[..i];
        }
    }
    let b = m.as_bytes();
    if b.len() > 9 && b[b.len() - 9] == b'-' && b[b.len() - 8..].iter().all(u8::is_ascii_digit) {
        m = &m[..m.len() - 9];
    }
    m.to_string()
}

pub fn plan(p: &str) -> String {
    let mut c = p.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

pub fn ahora_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn numeros_como_tokenmeter() {
        assert_eq!(num_corto(950, false), "950");
        assert_eq!(num_corto(1_250, false), "1,3 k");
        assert_eq!(num_corto(31_744, false), "32 k");
        assert_eq!(num_corto(1_086_000, false), "1,1 M");
        assert_eq!(num_corto(193_600_032, false), "194 M");
        assert_eq!(num_corto(6_258_840_266, false), "6,26 mil M");
        assert_eq!(num_corto(193_600_032, true), "193.600.032");
        assert_eq!(num(124_506_666, true), "124.506.666");
    }

    #[test]
    fn porcentajes_y_tiempos() {
        assert_eq!(pct(0.4), "<1%");
        assert_eq!(pct(26.4), "26%");
        assert_eq!(pct(0.0), "0%");
        assert_eq!(compacto(5460), "1h 31m");
        assert_eq!(compacto(30), "1 min");
        assert_eq!(lapso(6 * 86400 + 3600), "6 d 1 h");
        assert_eq!(visto_corto(1000, 1060), "ahora");
        assert_eq!(visto_corto(1000, 1000 + 6 * 86400), "hace 6 d");
    }

    #[test]
    fn modelos() {
        assert_eq!(modelo_corto("claude-opus-5-5"), "opus-5-5");
        assert_eq!(modelo_corto("claude-sonnet-4-5-20250929"), "sonnet-4-5");
        assert_eq!(modelo_corto("claude-fable-5-2[1m]"), "fable-5-2");
        assert_eq!(modelo_corto("gpt-6.2-astra"), "gpt-6.2-astra");
        assert_eq!(plan("plus"), "Plus");
    }
}
