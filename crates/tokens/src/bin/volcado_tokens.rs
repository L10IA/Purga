//! Volcado de comprobación: hace lo mismo que `Tokenmeter.exe --nocache --dump <archivo>`
//! (escaneo completo sin caché) y escribe el mismo TSV, para comparar los números.
//!
//! Uso: `volcado_tokens <salida.tsv> [--ini <purga.ini>] [--cache] [--demo]`
//!   --ini    configuración (por defecto, purga.ini junto al programa; se crea si no existe)
//!   --cache  usar y actualizar la caché de %LOCALAPPDATA%\Purga (como el widget)
//!   --demo   no leer nada (vista de demostración)

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut salida: Option<PathBuf> = None;
    let mut ini: Option<PathBuf> = None;
    let (mut cache, mut demo) = (false, false);
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--ini") => ini = args.next().map(PathBuf::from),
            Some("--cache") => cache = true,
            Some("--demo") => demo = true,
            Some("--nocache") => cache = false,
            _ if salida.is_none() => salida = Some(PathBuf::from(a)),
            _ => {
                eprintln!("argumento de más: {}", a.to_string_lossy());
                return ExitCode::from(2);
            }
        }
    }
    let Some(salida) = salida else {
        eprintln!("uso: volcado_tokens <salida.tsv> [--ini <purga.ini>] [--cache] [--demo]");
        return ExitCode::from(2);
    };
    let ini = ini.unwrap_or_else(|| {
        std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("purga.ini"))).unwrap_or_else(|| "purga.ini".into())
    });
    let mut cfg = tokens::Config::cargar(&ini);
    let mut motor = tokens::Motor::nuevo(&cfg, cache && !demo, !demo);
    if demo {
        motor.cargar_demo();
    } else if motor.escanear(&mut cfg) {
        if let Err(e) = cfg.guardar() {
            eprintln!("no se pudo guardar {}: {e}", ini.display());
        }
    }
    match std::fs::write(&salida, motor.volcado()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("no se pudo escribir {}: {e}", salida.display());
            ExitCode::FAILURE
        }
    }
}
