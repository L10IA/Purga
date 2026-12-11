//! Inicio de sesión (C#: `Login`). Abre el inicio de sesión OFICIAL de cada herramienta, que se
//! completa en el navegador. Medidas de seguridad:
//!   - Se ejecuta el .exe directamente (sin cmd ni PowerShell): ningún texto se interpreta como comando.
//!   - Argumentos fijos; el único dato variable (el correo) se valida con un patrón estricto.
//!   - Solo se aceptan rutas absolutas a archivos .exe en discos locales (rutas conocidas, PATH o el .ini).
//!   - Purga no lee la salida del programa ni ve, guarda o transmite contraseñas o tokens.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

use crate::config::Config;
use crate::vista::Tipo;

const DISCO_FIJO: u32 = 3; // DRIVE_FIXED

fn alnum(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}

/// ¿Es un correo «seguro» para pasarlo como argumento? Equivale a la expresión del C#:
/// `\A[A-Za-z0-9][A-Za-z0-9._%+\-]{0,63}@[A-Za-z0-9][A-Za-z0-9.\-]{0,189}\.[A-Za-z]{2,24}\z`.
pub fn correo_seguro(e: &str) -> bool {
    if e.is_empty() || e.len() > 254 || !e.is_ascii() {
        return false;
    }
    let Some((local, dominio)) = e.split_once('@') else { return false };
    let l = local.as_bytes();
    if l.is_empty() || l.len() > 64 || !alnum(l[0]) || !l[1..].iter().all(|&c| alnum(c) || b"._%+-".contains(&c)) {
        return false;
    }
    // El TLD solo lleva letras, así que el punto que lo separa es el último.
    let Some((cabeza, tld)) = dominio.rsplit_once('.') else { return false };
    let (c, t) = (cabeza.as_bytes(), tld.as_bytes());
    if !(2..=24).contains(&t.len()) || !t.iter().all(u8::is_ascii_alphabetic) {
        return false;
    }
    !c.is_empty() && c.len() <= 190 && alnum(c[0]) && c[1..].iter().all(|&x| alnum(x) || x == b'.' || x == b'-')
}

/// Devuelve la ruta completa si `f` es exactamente el programa esperado en un disco local.
fn comprobar(f: &str, nombre_exe: &str) -> Option<PathBuf> {
    let f = f.trim();
    let b = f.as_bytes();
    // Solo "X:\..." en un disco local: nada de rutas de red (\\servidor), relativas o "C:archivo".
    if f.chars().count() < 4 || !b[0].is_ascii_alphabetic() || b[1] != b':' || (b[2] != b'\\' && b[2] != b'/') {
        return None;
    }
    if f[2..].contains(':') {
        return None; // sin flujos alternativos (a.txt:x.exe)
    }
    let completa = std::path::absolute(f).ok()?;
    if !completa.file_name()?.to_string_lossy().eq_ignore_ascii_case(nombre_exe) {
        return None;
    }
    let raiz: Vec<u16> = format!("{}:\\\0", &f[..1]).encode_utf16().collect();
    // SAFETY: texto terminado en cero que vive toda la llamada.
    if unsafe { GetDriveTypeW(raiz.as_ptr()) } != DISCO_FIJO {
        return None;
    }
    completa.is_file().then_some(completa)
}

/// Busca un programa: la ruta configurada manda; si no hay, las rutas conocidas y luego el PATH.
pub fn buscar_exe(configurado: &str, nombre_exe: &str, conocidas: &[PathBuf]) -> Option<PathBuf> {
    if !configurado.is_empty() {
        return comprobar(configurado, nombre_exe);
    }
    for k in conocidas {
        if let Some(f) = comprobar(&k.to_string_lossy(), nombre_exe) {
            return Some(f);
        }
    }
    let path = std::env::var("PATH").unwrap_or_default();
    for crudo in path.split(';') {
        let dir = crudo.trim().trim_matches('"');
        if dir.is_empty() {
            continue;
        }
        if let Some(f) = comprobar(&Path::new(dir).join(nombre_exe).to_string_lossy(), nombre_exe) {
            return Some(f);
        }
    }
    None
}

fn nombre_exe(t: Tipo) -> &'static str {
    match t {
        Tipo::Claude => "claude.exe",
        Tipo::Codex => "codex.exe",
        Tipo::Antigravity => "Antigravity.exe",
    }
}

/// Ruta del programa de una herramienta, o `None` si no está.
pub fn ruta_exe(t: Tipo, cfg: &Config) -> Option<PathBuf> {
    let casa = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default());
    match t {
        Tipo::Claude => buscar_exe(&cfg.exe_claude, "claude.exe", &[casa.join(".local").join("bin").join("claude.exe")]),
        Tipo::Codex => buscar_exe(&cfg.exe_codex, "codex.exe", &[local.join("Programs").join("OpenAI").join("Codex").join("bin").join("codex.exe")]),
        Tipo::Antigravity => buscar_exe(&cfg.exe_antigravity, "Antigravity.exe", &[local.join("Programs").join("antigravity").join("Antigravity.exe")]),
    }
}

/// Abre el inicio de sesión de la herramienta (lo que hace pulsar el correo de una cuenta en el widget).
/// Claude: `claude auth login [--email=correo]`; Codex: `codex login`; Antigravity: abre la aplicación
/// (allí se cambia de cuenta). La herramienta muestra su propia ventana. Devuelve el proceso para
/// esperar a que termine (código 0 = sesión iniciada) o un mensaje de error para mostrar.
pub fn iniciar_sesion(t: Tipo, correo: &str, cfg: &Config) -> Result<Child, String> {
    let Some(exe) = ruta_exe(t, cfg) else {
        return Err(format!("No encontré {}. Indica su ruta en purga.ini (Configurar cuentas…).", nombre_exe(t)));
    };
    let mut c = Command::new(&exe);
    match t {
        Tipo::Claude => {
            c.args(["auth", "login"]);
            if correo_seguro(correo) {
                c.arg(format!("--email={correo}"));
            }
        }
        Tipo::Codex => {
            c.arg("login");
        }
        Tipo::Antigravity => {}
    }
    if let Some(casa) = std::env::var_os("USERPROFILE") {
        c.current_dir(casa);
    }
    c.spawn().map_err(|e| format!("No se pudo abrir el inicio de sesión: {e}"))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn correos() {
        for ok in ["a@b.co", "ana.r+x@correo.example", "x_y%z@sub-dominio.ejemplo.museum", "1@2.ab"] {
            assert!(correo_seguro(ok), "{ok}");
        }
        for mal in [
            "", "@b.co", ".a@b.co", "a@.b.co", "a@b.c", "a@b", "a@b.c0m", "a b@c.co", "a@b.co\n", "a@b@c.co", "a\"@b.co",
            "ñ@b.co", "a@b.co;calc", "-a@b.co", "a@b.abcdefghijklmnopqrstuvwxy",
        ] {
            assert!(!correo_seguro(mal), "{mal:?}");
        }
        assert!(correo_seguro(&format!("{}@b.co", "a".repeat(64))));
        assert!(!correo_seguro(&format!("{}@b.co", "a".repeat(65))));
    }

    #[test]
    fn rutas_de_programa() {
        assert!(comprobar("\\\\servidor\\x\\claude.exe", "claude.exe").is_none());
        assert!(comprobar("C:claude.exe", "claude.exe").is_none());
        assert!(comprobar("claude.exe", "claude.exe").is_none());
        assert!(comprobar("C:\\a.txt:claude.exe", "claude.exe").is_none());
        let cmd = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into()) + "\\System32\\cmd.exe";
        assert!(comprobar(&cmd, "cmd.exe").is_some());
        assert!(comprobar(&cmd, "claude.exe").is_none());
        assert!(buscar_exe("", "cmd.exe", &[]).is_some()); // por el PATH
        assert!(buscar_exe("C:\\no\\existe\\cmd.exe", "cmd.exe", &[]).is_none()); // la ruta del .ini manda
    }
}
