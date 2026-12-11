//! Barra de estado de Claude Code para Purga.
//!
//! Claude Code le pasa un JSON por la entrada estándar. Este programa guarda los límites reales del
//! plan (`rate_limits`) en `~/.claude/purga/limites.txt`, que lee Purga, y luego pasa la misma
//! entrada a la barra de estado que hubiera antes (su comando está en `~/.claude/purga/linea-original.txt`),
//! así que la barra se sigue viendo igual. Si algo falla, la barra no se rompe: solo no se guarda.

use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn main() {
    let mut entrada = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut entrada);
    let carpeta = tokens::plan_claude::carpeta(&tokens::plan_claude::dir_claude_usuario());
    let _ = tokens::plan_claude::guardar(&carpeta, &entrada);

    let original = std::fs::read_to_string(carpeta.join("linea-original.txt")).unwrap_or_default();
    let original = original.trim();
    if !original.is_empty() && !original.to_lowercase().contains("purga-linea") {
        // cmd /s quita las comillas de fuera y deja el comando tal cual lo tenía Claude Code.
        let hijo = Command::new("cmd")
            .raw_arg(format!("/d /s /c \"{original}\""))
            .stdin(Stdio::piped())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
        if let Ok(mut h) = hijo {
            if let Some(mut e) = h.stdin.take() {
                let _ = e.write_all(&entrada);
            }
            let codigo = h.wait().ok().and_then(|s| s.code()).unwrap_or(0);
            std::process::exit(codigo);
        }
    }
    println!("Claude Code");
}
