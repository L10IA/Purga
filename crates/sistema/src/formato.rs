//! Textos derivados de los datos: resumen de la línea de comandos y porcentajes.

/// Lo que distingue una instancia de otra a partir de su línea de comandos:
/// en navegadores y Electron, el tipo de subproceso («renderer · extensión»); en el resto, los
/// argumentos (con la carpeta del usuario abreviada a «~»). `None` si no hay argumentos.
pub fn resumir_linea(linea: &str, hogar: &str) -> Option<String> {
    let s = linea.trim();
    let resto = if let Some(r) = s.strip_prefix('"') {
        r.find('"').map_or("", |q| &r[q + 1..])
    } else {
        s.find(' ').map_or("", |e| &s[e + 1..])
    };
    let resto = resto.trim();
    if resto.is_empty() {
        return None;
    }
    if let Some(tipo) = bandera(resto, "--type=") {
        let mut t = tipo.to_string();
        if let Some(sub) = bandera(resto, "--utility-sub-type=") {
            let sub = match sub.rfind('.') {
                Some(p) if p + 1 < sub.len() => &sub[p + 1..],
                _ => sub,
            };
            t.push_str(" · ");
            t.push_str(sub);
        }
        if resto.contains("--extension-process") {
            t.push_str(" · extensión");
        }
        return Some(t);
    }
    let s = if hogar.chars().count() > 3 { resto.replace(hogar, "~") } else { resto.to_string() };
    Some(if s.chars().count() > 260 { s.chars().take(260).collect() } else { s })
}

/// Valor de `--nombre=valor` (sin comillas), o `None`.
pub fn bandera<'a>(s: &'a str, nombre: &str) -> Option<&'a str> {
    let i = s.find(nombre)? + nombre.len();
    let v = &s[i..];
    let v = v.find(' ').map_or(v, |e| &v[..e]).trim_matches('"');
    (!v.is_empty()).then_some(v)
}

/// «2,5 %» por debajo de 10 y «37 %» desde 10.
pub fn pct(v: f32) -> String {
    if v < 10.0 {
        format!("{:.1} %", v).replace('.', ",")
    } else {
        format!("{:.0} %", v)
    }
}

/// Porcentaje entero: «37 %».
pub fn pct_entero(v: f32) -> String {
    format!("{:.0} %", v)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const H: &str = "C:\\Users\\ana";

    #[test]
    fn sin_argumentos() {
        assert_eq!(resumir_linea("C:\\Windows\\notepad.exe", H), None);
        assert_eq!(resumir_linea("\"C:\\Program Files\\App\\app.exe\"  ", H), None);
    }

    #[test]
    fn argumentos_y_carpeta_de_usuario() {
        assert_eq!(resumir_linea("node.exe C:\\Users\\ana\\proyecto\\server.js --port 3000", H).as_deref(), Some("~\\proyecto\\server.js --port 3000"));
        assert_eq!(resumir_linea("\"C:\\a b\\python.exe\" -m http.server", H).as_deref(), Some("-m http.server"));
    }

    #[test]
    fn subprocesos_de_navegador() {
        let l = "\"C:\\Chrome\\chrome.exe\" --type=renderer --extension-process --lang=es";
        assert_eq!(resumir_linea(l, H).as_deref(), Some("renderer · extensión"));
        let l = "\"C:\\Chrome\\chrome.exe\" --type=utility --utility-sub-type=network.mojom.NetworkService --x";
        assert_eq!(resumir_linea(l, H).as_deref(), Some("utility · NetworkService"));
        assert_eq!(bandera("--type=\"gpu-process\" --a", "--type="), Some("gpu-process"));
        assert_eq!(bandera("--type= --a", "--type="), None);
    }

    #[test]
    fn largo_maximo() {
        let l = format!("x.exe {}", "á".repeat(400));
        assert_eq!(resumir_linea(&l, H).map(|s| s.chars().count()), Some(260));
    }

    #[test]
    fn porcentajes() {
        assert_eq!(pct(2.54), "2,5 %");
        assert_eq!(pct(37.4), "37 %");
        assert_eq!(pct_entero(99.6), "100 %");
    }
}
