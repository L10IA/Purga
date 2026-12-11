//! Abre el panel solo, con su propio bucle de mensajes.
//!
//! `cargo run -p panel --example probar_panel` abre la ventana normal.
//! `... -- --captura C:\ruta\panel.png [orden ...]` espera a tener datos, aplica las órdenes de
//! `panel::simular` (p. ej. `gpu`, `seleccionar:0`, `desplegar:1`, `menu`), pinta un fotograma en un
//! PNG del tamaño de la ventana y sale. Con la orden `menu` guarda también `<ruta>-menu.png`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows_sys::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

fn bombear(hasta: Instant) {
    // SAFETY: bucle de mensajes estándar de este hilo.
    unsafe {
        let mut m: MSG = std::mem::zeroed();
        while Instant::now() < hasta {
            while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }
}

fn main() {
    // SAFETY: se llama antes de crear ventanas.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    dibujo::iniciar();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let captura = args.iter().position(|a| a == "--captura").and_then(|i| args.get(i + 1).cloned());
    let ordenes: Vec<String> = match args.iter().position(|a| a == "--captura") {
        Some(i) => args.iter().skip(i + 2).cloned().collect(),
        None => Vec::new(),
    };

    let mon = Rc::new(RefCell::new(sistema::Monitor::nuevo()));
    let ajustes = panel::Ajustes::default();
    panel::abrir(mon, ajustes, Box::new(|a| println!("ajustes: {a:?}")));

    if let Some(ruta) = captura {
        bombear(Instant::now() + Duration::from_millis(1600)); // dos muestras: CPU y GPU en %
        let mut menu = false;
        for o in &ordenes {
            panel::simular(o);
            menu |= o == "menu";
            bombear(Instant::now() + Duration::from_millis(120));
        }
        let ok = panel::capturar(&ruta);
        println!("captura {}: {ruta}", if ok { "guardada" } else { "FALLÓ" });
        if menu {
            let r = format!("{}-menu.png", ruta.trim_end_matches(".png"));
            println!("menú {}: {r}", if panel::capturar_menu(&r) { "guardado" } else { "FALLÓ" });
        }
        panel::cerrar();
        return;
    }

    // SAFETY: bucle de mensajes estándar de este hilo.
    unsafe {
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
            if !panel::abierto() {
                break;
            }
        }
    }
}
