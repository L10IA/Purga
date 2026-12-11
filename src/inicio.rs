//! «Iniciar con Windows»: valor «Purga» en HKCU\...\Run.

use std::ptr::null_mut;
use windows_sys::Win32::System::Registry::*;

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const NOMBRE: &str = "Purga";

fn abrir(escribir: bool) -> Option<HKEY> {
    let mut k: HKEY = null_mut();
    let ruta = dibujo::w(RUN);
    let acceso = if escribir { KEY_SET_VALUE | KEY_QUERY_VALUE } else { KEY_QUERY_VALUE };
    // SAFETY: ruta terminada en cero; la clave se cierra en quien llama.
    let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, ruta.as_ptr(), 0, acceso, &mut k) };
    (r == 0).then_some(k)
}

pub fn activado() -> bool {
    let Some(k) = abrir(false) else { return false };
    let n = dibujo::w(NOMBRE);
    // SAFETY: clave abierta arriba; solo se pregunta si existe el valor.
    unsafe {
        let r = RegQueryValueExW(k, n.as_ptr(), null_mut(), null_mut(), null_mut(), null_mut());
        RegCloseKey(k);
        r == 0
    }
}

pub fn poner(si: bool) {
    let Some(k) = abrir(true) else { return };
    let n = dibujo::w(NOMBRE);
    // SAFETY: clave abierta arriba; datos terminados en cero con su tamaño en bytes.
    unsafe {
        if si {
            if let Ok(exe) = std::env::current_exe() {
                let v = dibujo::w(&format!("\"{}\"", exe.display()));
                RegSetValueExW(k, n.as_ptr(), 0, REG_SZ, v.as_ptr().cast(), (v.len() * 2) as u32);
            }
        } else {
            RegDeleteValueW(k, n.as_ptr());
        }
        RegCloseKey(k);
    }
}
