//! Configuración en `purga.ini`. Mismas claves y secciones `[Cuenta]` que `tokenmeter.ini`, así que
//! el archivo de Tokenmeter se puede copiar tal cual (`Language` se ignora: el programa es solo en español).

use std::path::{Path, PathBuf};

use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;

/// Una cuenta de la configuración (C#: `AccountCfg`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CuentaCfg {
    /// `claude`, `codex` o `antigravity` (en minúsculas).
    pub tipo: String,
    /// Correo (Claude, Antigravity) o id de cuenta (Codex).
    pub id: String,
    /// Nombre que se muestra.
    pub nombre: String,
    /// Correo (en Codex, el del id_token).
    pub correo: String,
    /// No mostrarla.
    pub oculta: bool,
    /// Asignarle el uso anterior a que se empezara a seguir las cuentas.
    pub historial: bool,
    /// Tokens por día (0 = comparar con el récord).
    pub limite_diario: i64,
    /// Tokens del plan en 5 h (0 = comparar con el récord).
    pub limite_5h: i64,
    /// Tokens del plan en 7 días (0 = comparar con el récord).
    pub limite_semanal: i64,
}

/// Configuración completa (C#: `Config`, más las claves nuevas de Purga).
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// Archivo del que se leyó y en el que se guarda.
    pub ruta: PathBuf,
    /// `ClaudeDir`: carpeta de Claude Code (por defecto `~/.claude` o `CLAUDE_CONFIG_DIR`).
    pub dir_claude: String,
    /// `CodexDir`: carpeta de Codex (por defecto `~/.codex` o `CODEX_HOME`).
    pub dir_codex: String,
    /// `GeminiDir`: carpeta de Gemini/Antigravity (por defecto `~/.gemini`).
    pub dir_gemini: String,
    /// `AntigravityAppDir`: datos de la aplicación Antigravity (por defecto `%APPDATA%\Antigravity`).
    pub dir_antigravity_app: String,
    /// `ClaudeExe`: ruta de claude.exe para iniciar sesión (vacío = buscarlo).
    pub exe_claude: String,
    /// `CodexExe`.
    pub exe_codex: String,
    /// `AntigravityExe`.
    pub exe_antigravity: String,
    /// `Days`: días de historial (7-365).
    pub dias: i32,
    /// `RefreshSeconds`: segundos entre lecturas de tokens (5-3600).
    pub segundos_refresco: i32,
    /// `X`: posición del widget (`i32::MIN` = sin guardar).
    pub x: i32,
    /// `Y`.
    pub y: i32,
    /// `TopMost`: siempre encima.
    pub encima: bool,
    /// `Exact`: números exactos.
    pub exacto: bool,
    /// `ShowClaude`.
    pub mostrar_claude: bool,
    /// `ShowCodex`.
    pub mostrar_codex: bool,
    /// `ShowAntigravity`.
    pub mostrar_antigravity: bool,
    /// `Opacity` (0.3-1).
    pub opacidad: f64,
    /// `IntervaloSistema`: milisegundos entre lecturas de RAM y CPU (1000, 2000 o 5000).
    pub intervalo_sistema: u32,
    /// `PanelX`: posición del panel de procesos (`i32::MIN` = sin guardar).
    pub panel_x: i32,
    /// `PanelY`.
    pub panel_y: i32,
    /// `PanelAncho`.
    pub panel_ancho: i32,
    /// `PanelAlto`.
    pub panel_alto: i32,
    /// `AgruparPorApp`: agrupar los procesos por aplicación.
    pub agrupar_por_app: bool,
    /// `MostrarSistema`: mostrar RAM, memoria gráfica y CPU en el widget.
    pub mostrar_sistema: bool,
    /// Secciones `[Cuenta]`.
    pub cuentas: Vec<CuentaCfg>,
}

fn entorno(nombre: &str) -> Option<String> {
    std::env::var(nombre).ok().filter(|v| !v.is_empty())
}

fn unir(a: &str, b: &str) -> String {
    Path::new(a).join(b).to_string_lossy().into_owned()
}

/// Expande `%VARIABLES%` como `Environment.ExpandEnvironmentVariables` (que usa esta misma función).
fn expandir(v: &str) -> String {
    if !v.contains('%') {
        return v.to_string();
    }
    let ancho: Vec<u16> = v.encode_utf16().chain(Some(0)).collect();
    let mut tam = 1024u32;
    loop {
        let mut sal = vec![0u16; tam as usize];
        // SAFETY: origen terminado en cero; destino con `tam` elementos.
        let n = unsafe { ExpandEnvironmentStringsW(ancho.as_ptr(), sal.as_mut_ptr(), tam) };
        if n == 0 {
            return v.to_string();
        }
        if n <= tam {
            return String::from_utf16_lossy(&sal[..(n as usize).saturating_sub(1)]);
        }
        tam = n;
    }
}

fn entero(s: &str, def: i32) -> i32 {
    s.trim().parse().unwrap_or(def)
}

fn largo(s: &str) -> i64 {
    let s: String = s.chars().filter(|c| !matches!(c, '_' | '.' | ',')).collect();
    s.trim().parse::<i64>().map(|v| v.max(0)).unwrap_or(0)
}

fn booleano(s: &str) -> bool {
    matches!(s.to_lowercase().as_str(), "true" | "1" | "yes" | "si" | "sí")
}

fn b(v: bool) -> &'static str {
    if v {
        "true"
    } else {
        "false"
    }
}

/// Quita saltos de línea y otros caracteres de control: un valor no puede crear líneas nuevas en el .ini.
fn limpio(s: &str) -> String {
    s.chars().filter(|&c| c >= ' ' && c != '\u{7f}').collect()
}

fn opcional(v: i32) -> String {
    if v == i32::MIN {
        String::new()
    } else {
        v.to_string()
    }
}

impl Config {
    /// Valores por defecto (carpetas habituales y variables de entorno).
    pub fn por_defecto(ruta: &Path) -> Config {
        let casa = entorno("USERPROFILE").unwrap_or_default();
        let appdata = entorno("APPDATA").unwrap_or_default();
        Config {
            ruta: ruta.to_path_buf(),
            dir_claude: entorno("CLAUDE_CONFIG_DIR").unwrap_or_else(|| unir(&casa, ".claude")),
            dir_codex: entorno("CODEX_HOME").unwrap_or_else(|| unir(&casa, ".codex")),
            dir_gemini: unir(&casa, ".gemini"),
            dir_antigravity_app: unir(&appdata, "Antigravity"),
            exe_claude: String::new(),
            exe_codex: String::new(),
            exe_antigravity: String::new(),
            dias: 30,
            segundos_refresco: 30,
            x: i32::MIN,
            y: i32::MIN,
            encima: false,
            exacto: false,
            mostrar_claude: true,
            mostrar_codex: true,
            mostrar_antigravity: true,
            opacidad: 0.97,
            intervalo_sistema: 2000,
            panel_x: i32::MIN,
            panel_y: i32::MIN,
            panel_ancho: i32::MIN,
            panel_alto: i32::MIN,
            agrupar_por_app: true,
            mostrar_sistema: true,
            cuentas: vec![],
        }
    }

    /// Lee `ruta`. Si no existe, lo crea con los valores por defecto. Si no se puede leer, devuelve
    /// los valores por defecto (sin tocar el archivo).
    pub fn cargar(ruta: &Path) -> Config {
        match std::fs::read(ruta) {
            Ok(bytes) => {
                let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
                Config::desde_texto(ruta, &String::from_utf8_lossy(bytes))
            }
            Err(e) => {
                let c = Config::por_defecto(ruta);
                if e.kind() == std::io::ErrorKind::NotFound {
                    let _ = c.guardar();
                }
                c
            }
        }
    }

    /// Interpreta el texto de un .ini.
    pub fn desde_texto(ruta: &Path, texto: &str) -> Config {
        let mut c = Config::por_defecto(ruta);
        let mut en_cuenta = false;
        for crudo in texto.split(['\n', '\r']) {
            let linea = crudo.trim();
            if linea.is_empty() || linea.starts_with('#') || linea.starts_with(';') {
                continue;
            }
            if linea.starts_with('[') {
                let sec = linea.trim_matches(['[', ']', ' ']).to_lowercase();
                en_cuenta = sec == "cuenta" || sec == "account";
                if en_cuenta {
                    c.cuentas.push(CuentaCfg::default());
                }
                continue;
            }
            let Some(eq) = linea.find('=').filter(|&e| e > 0) else { continue };
            let k = linea[..eq].trim().to_lowercase();
            let v = linea[eq + 1..].trim();
            if en_cuenta {
                let Some(a) = c.cuentas.last_mut() else { continue };
                match k.as_str() {
                    "tipo" | "type" => a.tipo = v.to_lowercase(),
                    "id" => a.id = v.to_string(),
                    "nombre" | "name" => a.nombre = v.to_string(),
                    "correo" | "email" => a.correo = v.to_string(),
                    "oculta" | "hidden" => a.oculta = booleano(v),
                    "historial" | "history" => a.historial = booleano(v),
                    "limitediario" | "dailylimit" => a.limite_diario = largo(v),
                    "limite5h" | "limit5h" => a.limite_5h = largo(v),
                    "limitesemanal" | "weeklylimit" => a.limite_semanal = largo(v),
                    _ => {}
                }
                continue;
            }
            let v = expandir(v);
            let v = v.as_str();
            match k.as_str() {
                "claudedir" if !v.is_empty() => c.dir_claude = v.to_string(),
                "codexdir" if !v.is_empty() => c.dir_codex = v.to_string(),
                "geminidir" if !v.is_empty() => c.dir_gemini = v.to_string(),
                "antigravityappdir" if !v.is_empty() => c.dir_antigravity_app = v.to_string(),
                "claudeexe" => c.exe_claude = v.to_string(),
                "codexexe" => c.exe_codex = v.to_string(),
                "antigravityexe" => c.exe_antigravity = v.to_string(),
                "days" => c.dias = entero(v, 30).clamp(7, 365),
                "refreshseconds" => c.segundos_refresco = entero(v, 30).clamp(5, 3600),
                "x" => c.x = entero(v, i32::MIN),
                "y" => c.y = entero(v, i32::MIN),
                "topmost" => c.encima = booleano(v),
                "exact" => c.exacto = booleano(v),
                "showclaude" => c.mostrar_claude = booleano(v),
                "showcodex" => c.mostrar_codex = booleano(v),
                "showantigravity" => c.mostrar_antigravity = booleano(v),
                "opacity" => {
                    if let Ok(o) = v.parse::<f64>() {
                        if o.is_finite() {
                            c.opacidad = o.clamp(0.3, 1.0);
                        }
                    }
                }
                "intervalosistema" => {
                    let ms = entero(v, 2000);
                    c.intervalo_sistema = if matches!(ms, 1000 | 2000 | 5000) { ms as u32 } else { 2000 };
                }
                "panelx" => c.panel_x = entero(v, i32::MIN),
                "panely" => c.panel_y = entero(v, i32::MIN),
                "panelancho" => c.panel_ancho = entero(v, i32::MIN),
                "panelalto" => c.panel_alto = entero(v, i32::MIN),
                "agruparporapp" => c.agrupar_por_app = booleano(v),
                "mostrarsistema" => c.mostrar_sistema = booleano(v),
                _ => {} // incluye «Language», que ya no se usa
            }
        }
        c
    }

    /// Cuenta de un tipo por id (sin distinguir mayúsculas).
    pub fn buscar(&self, tipo: &str, id: &str) -> Option<&CuentaCfg> {
        self.cuentas.iter().find(|a| a.tipo == tipo && a.id.to_lowercase() == id.to_lowercase())
    }

    pub(crate) fn buscar_mut(&mut self, tipo: &str, id: &str) -> Option<&mut CuentaCfg> {
        self.cuentas.iter_mut().find(|a| a.tipo == tipo && a.id.to_lowercase() == id.to_lowercase())
    }

    /// Texto del .ini (con comentarios y saltos de línea de Windows).
    pub fn a_texto(&self) -> String {
        let mut l: Vec<String> = vec![];
        let mut p = |s: String| l.push(s);
        p("# Purga: configuración".into());
        p("# Carpetas de datos de las herramientas de IA (vacío = la ruta por defecto)".into());
        p(format!("ClaudeDir={}", limpio(&self.dir_claude)));
        p(format!("CodexDir={}", limpio(&self.dir_codex)));
        p(format!("GeminiDir={}", limpio(&self.dir_gemini)));
        p(format!("AntigravityAppDir={}", limpio(&self.dir_antigravity_app)));
        p("# Programas para el botón «Iniciar sesión» (vacío = buscarlos solo; únicamente archivos .exe)".into());
        p(format!("ClaudeExe={}", limpio(&self.exe_claude)));
        p(format!("CodexExe={}", limpio(&self.exe_codex)));
        p(format!("AntigravityExe={}", limpio(&self.exe_antigravity)));
        p("# Días de historial de tokens (7-365) y segundos entre lecturas de tokens (5-3600)".into());
        p(format!("Days={}", self.dias));
        p(format!("RefreshSeconds={}", self.segundos_refresco));
        p("# Milisegundos entre lecturas de RAM, memoria gráfica y CPU: 1000, 2000 o 5000".into());
        p(format!("IntervaloSistema={}", self.intervalo_sistema));
        p("# Qué mostrar en el widget: cada herramienta de IA y el bloque de sistema (RAM, memoria gráfica, CPU)".into());
        p(format!("ShowClaude={}", b(self.mostrar_claude)));
        p(format!("ShowCodex={}", b(self.mostrar_codex)));
        p(format!("ShowAntigravity={}", b(self.mostrar_antigravity)));
        p(format!("MostrarSistema={}", b(self.mostrar_sistema)));
        p("# Siempre encima, números exactos y opacidad (0.30-1.00)".into());
        p(format!("TopMost={}", b(self.encima)));
        p(format!("Exact={}", b(self.exacto)));
        p(format!("Opacity={:.2}", self.opacidad));
        p("# Panel de procesos: agrupar los procesos de una misma aplicación".into());
        p(format!("AgruparPorApp={}", b(self.agrupar_por_app)));
        p("# Posición del widget (se guarda sola al arrastrar)".into());
        p(format!("X={}", opcional(self.x)));
        p(format!("Y={}", opcional(self.y)));
        p("# Posición y tamaño del panel de procesos (se guardan solos; vacío = por defecto)".into());
        p(format!("PanelX={}", opcional(self.panel_x)));
        p(format!("PanelY={}", opcional(self.panel_y)));
        p(format!("PanelAncho={}", opcional(self.panel_ancho)));
        p(format!("PanelAlto={}", opcional(self.panel_alto)));
        p(String::new());
        p("# ---------------------------------------------------------------- cuentas".into());
        p("# Purga añade aquí cada cuenta que detecta. Cambia «Nombre» a tu gusto.".into());
        p("#   Tipo         claude | codex | antigravity".into());
        p("#   Id           correo (Claude, Antigravity) o id de cuenta (Codex). No lo cambies.".into());
        p("#   Oculta=si    no mostrarla".into());
        p("#   Historial=si asignarle el uso anterior a que Purga empezara a seguir las cuentas".into());
        p("#   Limite5h / LimiteSemanal  tokens de tu plan en 5 h / 7 días para los medidores".into());
        p("#                (0 = comparar con tu récord). En Codex se usan los % reales del plan.".into());
        p("#   LimiteDiario tokens/día (0 = comparar con tu récord)".into());
        for a in &self.cuentas {
            p(String::new());
            p("[Cuenta]".into());
            p(format!("Tipo={}", limpio(&a.tipo)));
            p(format!("Id={}", limpio(&a.id)));
            p(format!("Nombre={}", limpio(&a.nombre)));
            if !a.correo.is_empty() {
                p(format!("Correo={}", limpio(&a.correo)));
            }
            p(format!("Oculta={}", if a.oculta { "si" } else { "no" }));
            p(format!("Historial={}", if a.historial { "si" } else { "no" }));
            p(format!("Limite5h={}", a.limite_5h));
            p(format!("LimiteSemanal={}", a.limite_semanal));
            p(format!("LimiteDiario={}", a.limite_diario));
        }
        let mut s = l.join("\r\n");
        s.push_str("\r\n");
        s
    }

    /// Guarda en [`Config::ruta`] (UTF-8 sin BOM). Escribe primero un temporal y lo renombra, para no
    /// dejar el archivo a medias.
    pub fn guardar(&self) -> std::io::Result<()> {
        if let Some(dir) = self.ruta.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let mut tmp = self.ruta.clone().into_os_string();
        tmp.push(".tmp");
        std::fs::write(&tmp, self.a_texto())?;
        std::fs::rename(&tmp, &self.ruta)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const TOKENMETER_INI: &str = "# Tokenmeter: configuración / settings\r\nClaudeDir=C:\\x\\.claude\r\nCodexDir=\r\nLanguage=auto\r\nDays=400\r\nRefreshSeconds=2\r\nShowCodex=false\r\nExact=true\r\nOpacity=0.5\r\nX=1350\r\nY=\r\n\r\n[Cuenta]\r\nTipo=Codex\r\nId=1960a6b9\r\nNombre=yo@x.com\r\nCorreo=yo@x.com\r\nOculta=no\r\nHistorial=sí\r\nLimite5h=1.000.000\r\nLimiteSemanal=-5\r\nLimiteDiario=2_000\r\n\r\n[Account]\r\nType=claude\r\nId=yo@x.com\r\nName=Personal\r\nHidden=yes\r\n[Otra]\r\nDays=10\r\n";

    #[test]
    fn lee_ini_de_tokenmeter() {
        let c = Config::desde_texto(Path::new("x.ini"), TOKENMETER_INI);
        assert_eq!(c.dir_claude, "C:\\x\\.claude");
        assert!(!c.dir_codex.is_empty()); // vacío = por defecto
        assert_eq!(c.dias, 10); // la última gana; 400 se recorta a 365 pero luego llega 10
        assert_eq!(c.segundos_refresco, 5);
        assert!(!c.mostrar_codex && c.mostrar_claude && c.exacto);
        assert_eq!(c.opacidad, 0.5);
        assert_eq!((c.x, c.y), (1350, i32::MIN));
        assert_eq!(c.intervalo_sistema, 2000);
        assert!(c.agrupar_por_app && c.mostrar_sistema);
        assert_eq!(c.cuentas.len(), 2);
        let a = &c.cuentas[0];
        assert_eq!((a.tipo.as_str(), a.id.as_str(), a.correo.as_str()), ("codex", "1960a6b9", "yo@x.com"));
        assert!(a.historial && !a.oculta);
        assert_eq!((a.limite_5h, a.limite_semanal, a.limite_diario), (1_000_000, 0, 2000));
        assert!(c.cuentas[1].oculta);
        assert_eq!(c.cuentas[1].nombre, "Personal");
        assert!(c.buscar("codex", "1960A6B9").is_some());
        assert!(c.buscar("claude", "1960a6b9").is_none());
    }

    #[test]
    fn ida_y_vuelta() {
        let mut c = Config::desde_texto(Path::new("x.ini"), TOKENMETER_INI);
        c.intervalo_sistema = 5000;
        c.panel_x = -20;
        c.panel_alto = 600;
        c.agrupar_por_app = false;
        c.mostrar_sistema = false;
        c.exe_codex = "C:\\a\r\nDays=7".into(); // un salto de línea no puede inyectar claves
        let texto = c.a_texto();
        assert!(!texto.contains("Language"));
        let d = Config::desde_texto(Path::new("x.ini"), &texto);
        c.exe_codex = "C:\\aDays=7".into();
        assert_eq!(c, d);
    }

    #[test]
    fn crea_el_archivo_si_falta() {
        let dir = std::env::temp_dir().join(format!("purga-ini-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ruta = dir.join("purga.ini");
        let c = Config::cargar(&ruta);
        assert!(ruta.exists());
        let d = Config::cargar(&ruta);
        assert_eq!(c, d);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
