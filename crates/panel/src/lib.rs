//! Ventana «Purga · procesos»: tarjetas de RAM, memoria gráfica y sistema con su historial,
//! lista de procesos agrupada por app y botón para finalizar procesos (con confirmación en dos pasos).
//!
//! Corre en el hilo de la interfaz, dentro del bucle de mensajes de quien la abre (que debe
//! llamar a `TranslateMessage` para que funcione la búsqueda). Todo se pinta con `dibujo::Lienzo`.
//!
//! ```ignore
//! panel::abrir(monitor.clone(), ajustes, Box::new(|a| guardar_en_ini(a)));
//! ```

mod extra;
mod lista;
mod menu;
mod texto;

use std::cell::{Cell, RefCell};
use std::ptr::null_mut;
use std::rc::Rc;
use std::time::{Duration, Instant};

use dibujo::{bytes, gb, mezclar, tema, w, Alin, Color, Fuentes, Lienzo, Rect};
use sistema::filas::{self, Columna};
use sistema::Monitor;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, EndPaint, GetDC, GetMonitorInfoW, InvalidateRect, MonitorFromRect, MonitorFromWindow,
    ReleaseDC, ScreenToClient, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use lista::{Evento, Lista};
use menu::{Accion, Elemento};
use texto::CampoTexto;

// ------------------------------------------------------------------ API pública

/// Lo que se recuerda del panel entre sesiones (lo guarda quien lo abre).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ajustes {
    /// Rectángulo de la ventana en píxeles físicos de pantalla. `i32::MIN` = sin guardar (se centra).
    pub x: i32,
    pub y: i32,
    pub ancho: i32,
    pub alto: i32,
    /// Cada cuánto se refresca: 1000, 2000 o 5000 ms.
    pub intervalo_ms: u32,
    /// «Agrupar por app».
    pub agrupar: bool,
}

impl Default for Ajustes {
    fn default() -> Self {
        Ajustes { x: i32::MIN, y: i32::MIN, ancho: i32::MIN, alto: i32::MIN, intervalo_ms: 2000, agrupar: true }
    }
}

/// Abre el panel (o lo trae al frente si ya está abierto). `al_cambiar` se llama al soltar tras
/// mover o redimensionar, y al cambiar el intervalo o «Agrupar por app».
pub fn abrir(mon: Rc<RefCell<Monitor>>, ajustes: Ajustes, al_cambiar: Box<dyn Fn(&Ajustes)>) {
    if abierto() {
        let h = HWND_PANEL.with(Cell::get);
        // SAFETY: ventana viva (comprobado en `abierto`).
        unsafe {
            if IsIconic(h) != 0 {
                ShowWindow(h, SW_RESTORE);
            }
            SetForegroundWindow(h);
        }
        return;
    }
    dibujo::iniciar();
    registrar_clase();
    let clase = w(CLASE);
    let titulo = w("Purga · procesos");
    let guardado = ajustes.x != i32::MIN && ajustes.y != i32::MIN && ajustes.ancho > 0 && ajustes.alto > 0 && {
        let rc = RECT { left: ajustes.x, top: ajustes.y, right: ajustes.x + ajustes.ancho, bottom: ajustes.y + ajustes.alto };
        // SAFETY: rectángulo local; solo comprueba si cae en algún monitor.
        !unsafe { MonitorFromRect(&rc, MONITOR_DEFAULTTONULL) }.is_null()
    };
    let (x, y, an, al) = if guardado { (ajustes.x, ajustes.y, ajustes.ancho, ajustes.alto) } else { (CW_USEDEFAULT, CW_USEDEFAULT, 800, 600) };
    // SAFETY: clase registrada; los mensajes previos al estado van a DefWindowProc.
    let h = unsafe {
        CreateWindowExW(
            0,
            clase.as_ptr(),
            titulo.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            x,
            y,
            an,
            al,
            null_mut(),
            null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        )
    };
    if h.is_null() {
        return;
    }
    let dpi = dibujo::dpi_de(h);
    dibujo::estilo_ventana(h, false);
    extra::colores_marco(h, tema::FONDO, tema::BORDE);
    let iconos = poner_iconos(h, dpi);
    if !guardado {
        // Tamaño por defecto (1180 × 800 a 100 %) centrado en el área de trabajo de su monitor.
        // SAFETY: estructura C de enteros; todo ceros es válido.
        let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        // SAFETY: ventana viva y estructura con su tamaño.
        unsafe { GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi) };
        let t = mi.rcWork;
        let esc = dpi as f32 / 96.0;
        let (tw, th) = (t.right - t.left, t.bottom - t.top);
        let an = ((1180.0 * esc) as i32).min((tw as f32 * 0.94) as i32);
        let al = ((800.0 * esc) as i32).min((th as f32 * 0.94) as i32);
        // SAFETY: ventana viva.
        unsafe { SetWindowPos(h, null_mut(), t.left + (tw - an) / 2, t.top + (th - al) / 2, an, al, SWP_NOZORDER | SWP_NOACTIVATE) };
    }
    let intervalo_idx = INTERVALOS.iter().enumerate().min_by_key(|(_, &v)| v.abs_diff(ajustes.intervalo_ms)).map_or(1, |(i, _)| i);
    let mut p = Panel {
        h,
        mon,
        al_cambiar: Rc::from(al_cambiar),
        dpi,
        esc: dpi as f32 / 96.0,
        f: Fuentes::crear(dpi),
        logo: extra::Imagen::de_bytes(include_bytes!("../../../assets/logo.png")),
        iconos,
        admin: sistema::es_administrador(),
        hist_ram: [0.0; HIST],
        hist_cpu: [0.0; HIST],
        hist_vram: Vec::new(),
        n_hist: 0,
        adaptador: 0,
        estado: None,
        armado: false,
        intervalo_idx,
        intervalo_actual: 0,
        busqueda: CampoTexto::default(),
        busq_desp: 0,
        foco: Foco::Lista,
        cursor_visible: true,
        activo: true,
        lista: Lista::nueva(ajustes.agrupar),
        z: Zonas::default(),
        hover: Zona::Nada,
        pulsado: Zona::Nada,
        arrastre_busq: false,
        raton: None,
        rastreando: false,
        fin_texto: "Finalizar".into(),
        fin_estilo: Estilo::Tinte,
        fin_activo: false,
        ctx: None,
        diferidas: Vec::new(),
        surrogado: 0,
        minimizado: false,
        ajustes,
    };
    p.lista.esc = p.esc;
    p.colocar();
    p.tick();
    p.poner_intervalo(700); // primera muestra rápida para tener CPU y GPU en %
    HWND_PANEL.with(|c| c.set(h));
    PANEL.with(|c| *c.borrow_mut() = Some(p));
    // SAFETY: ventana creada arriba.
    unsafe {
        ShowWindow(h, SW_SHOW);
        SetForegroundWindow(h);
    }
}

/// ¿Está abierto el panel?
pub fn abierto() -> bool {
    let h = HWND_PANEL.with(Cell::get);
    // SAFETY: IsWindow acepta cualquier valor.
    !h.is_null() && unsafe { IsWindow(h) } != 0
}

/// Cierra el panel (destruye su ventana; el programa sigue).
pub fn cerrar() {
    if abierto() {
        let h = HWND_PANEL.with(Cell::get);
        // SAFETY: ventana viva de este hilo.
        unsafe { DestroyWindow(h) };
    }
}

/// Pinta un fotograma del panel en un PNG del tamaño de la ventana (para revisar el aspecto).
pub fn capturar(ruta: &str) -> bool {
    PANEL.with(|c| {
        let Ok(mut g) = c.try_borrow_mut() else { return false };
        let Some(p) = g.as_mut() else { return false };
        let (an, al) = p.tam_cliente();
        // SAFETY: contexto de pantalla, liberado al final.
        let dc = unsafe { GetDC(null_mut()) };
        let ok = {
            let mut l = Lienzo::nuevo(dc, an, al, p.dpi);
            p.pintar(&mut l);
            l.guardar_png(ruta)
        };
        // SAFETY: obtenido arriba.
        unsafe { ReleaseDC(null_mut(), dc) };
        ok
    })
}

/// Pinta el menú contextual abierto en un PNG.
pub fn capturar_menu(ruta: &str) -> bool {
    menu::capturar(ruta)
}

/// Órdenes para el ejemplo de capturas: `gpu`, `ram`, `agrupar:0|1`, `seleccionar:N`,
/// `desplegar:N`, `buscar:texto`, `foco-busqueda`, `armar`, `menu`, `menu-senalar:N`, `estado:texto`,
/// `adaptador`, `refrescar`, `muestras:N`.
#[doc(hidden)]
pub fn simular(orden: &str) {
    let menu_en = PANEL.with(|c| {
        let mut g = c.try_borrow_mut().ok()?;
        let p = g.as_mut()?;
        let (o, arg) = orden.split_once(':').unwrap_or((orden, ""));
        let n: usize = arg.parse().unwrap_or(0);
        let mut menu_en = None;
        match o {
            "gpu" => p.poner_modo(true),
            "ram" => p.poner_modo(false),
            "agrupar" => {
                if p.lista.agrupada != (arg == "1") {
                    p.alternar_agrupar();
                }
            }
            "seleccionar" => {
                let e = p.lista.seleccionar(n);
                p.manejar(e);
            }
            "desplegar" => {
                let e = p.lista.alternar(n);
                p.manejar(e);
            }
            "buscar" => {
                p.busqueda.limpiar();
                p.busqueda.insertar(arg);
                p.busqueda_cambio();
            }
            "foco-busqueda" => p.foco = Foco::Busqueda,
            "armar" => p.armar_o_finalizar(),
            "menu" => menu_en = p.lista_punto_menu().filter(|_| !p.lista.sel.is_empty()),
            "estado" => p.poner_estado(arg, tema::OK, 60),
            "adaptador" => p.adaptador += 1,
            "refrescar" => p.tick(),
            "muestras" => {
                for _ in 0..n {
                    std::thread::sleep(Duration::from_millis(80));
                    p.tick();
                }
            }
            _ => {}
        }
        p.invalidar();
        Some(menu_en)
    });
    if let Some((x, y)) = menu_en.flatten() {
        PANEL.with(|c| {
            if let Some(p) = c.borrow_mut().as_mut() {
                p.abrir_menu(x, y);
            }
        });
    }
    if let Some(i) = orden.strip_prefix("menu-senalar:").and_then(|n| n.parse().ok()) {
        menu::senalar(i);
    }
}

// ------------------------------------------------------------------ estado

const CLASE: &str = "PurgaPanel";
const INTERVALOS: [u32; 3] = [1000, 2000, 5000];
const HIST: usize = 80;
const T_REFRESCO: usize = 1;
const T_ARMADO: usize = 2;
const T_CURSOR: usize = 3;
const WM_MOUSELEAVE: u32 = 0x02A3;

const G_FINALIZAR: &str = "\u{E74D}";
const G_ESCUDO: &str = "\u{EA18}";
const G_REFRESCAR: &str = "\u{E72C}";
const G_CAMBIAR: &str = "\u{E8AB}";
const G_LUPA: &str = "\u{E721}";
const BLANCO: Color = 0xFFFFFFFF;
const NEGRO: Color = 0xFF000000;

thread_local! {
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
    static HWND_PANEL: Cell<HWND> = const { Cell::new(null_mut()) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Zona {
    Nada,
    Admin,
    Seg(usize),
    Busqueda,
    Chip,
    Finalizar,
    Intervalo,
    Vram,
    Lista,
}

impl Zona {
    /// Mismo control (los dos segmentos cuentan como uno).
    fn mismo(self, o: Zona) -> bool {
        matches!((self, o), (Zona::Seg(_), Zona::Seg(_))) || self == o
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Estilo {
    Fantasma,
    Tinte,
    Solido,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Foco {
    Lista,
    Busqueda,
}

enum Diferida {
    Aviso,
    Elevar,
    Explorador(String),
}

#[derive(Default)]
struct Zonas {
    admin: Rect,
    ram: Rect,
    vram: Rect,
    sis: Rect,
    seg: Rect,
    busq: Rect,
    chip: Rect,
    fin: Rect,
    estado: Rect,
    intervalo: Rect,
}

/// Lo que hacía falta del menú contextual cuando se abrió.
struct CtxMenu {
    clave: String,
    ruta: Option<String>,
    pid: u32,
    linea: Option<String>,
}

struct Panel {
    h: HWND,
    mon: Rc<RefCell<Monitor>>,
    ajustes: Ajustes,
    al_cambiar: Rc<dyn Fn(&Ajustes)>,
    dpi: u32,
    esc: f32,
    f: Fuentes,
    logo: Option<extra::Imagen>,
    iconos: [HICON; 2],
    admin: bool,
    hist_ram: [f32; HIST],
    hist_cpu: [f32; HIST],
    hist_vram: Vec<[f32; HIST]>,
    n_hist: usize,
    adaptador: usize,
    estado: Option<(String, Color, Instant)>,
    armado: bool,
    intervalo_idx: usize,
    intervalo_actual: u32,
    busqueda: CampoTexto,
    busq_desp: i32,
    foco: Foco,
    cursor_visible: bool,
    activo: bool,
    lista: Lista,
    z: Zonas,
    hover: Zona,
    pulsado: Zona,
    arrastre_busq: bool,
    raton: Option<(i32, i32)>,
    rastreando: bool,
    fin_texto: String,
    fin_estilo: Estilo,
    fin_activo: bool,
    ctx: Option<CtxMenu>,
    diferidas: Vec<Diferida>,
    surrogado: u16,
    minimizado: bool,
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.f.borrar();
        for i in self.iconos {
            if !i.is_null() {
                // SAFETY: iconos cargados con LoadImageW por este panel.
                unsafe { DestroyIcon(i) };
            }
        }
    }
}

fn plural(n: usize) -> String {
    format!("{n} {}", if n == 1 { "proceso" } else { "procesos" })
}

fn empujar(h: &mut [f32; HIST], v: f32) {
    h.copy_within(1.., 0);
    h[HIST - 1] = v.clamp(0.0, 1.0);
}

fn teclas() -> (bool, bool) {
    // SAFETY: consulta el estado del teclado de este hilo.
    unsafe { (GetKeyState(VK_CONTROL as i32) < 0, GetKeyState(VK_SHIFT as i32) < 0) }
}

fn poner_iconos(h: HWND, dpi: u32) -> [HICON; 2] {
    let mut v = [null_mut(); 2];
    for (i, (tipo, metrica)) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)].into_iter().enumerate() {
        // SAFETY: recurso 1 = grupo de iconos que mete `empaquetar` en Purga.exe (si no está, nulo).
        unsafe {
            let tam = GetSystemMetricsForDpi(metrica, dpi);
            let ic = LoadImageW(GetModuleHandleW(std::ptr::null()), 1 as _, IMAGE_ICON, tam, tam, LR_DEFAULTCOLOR);
            if !ic.is_null() {
                SendMessageW(h, WM_SETICON, tipo as usize, ic as isize);
                v[i] = ic;
            }
        }
    }
    v
}

fn registrar_clase() {
    let clase = w(CLASE);
    // SAFETY: estructura local con punteros válidos; registrar dos veces solo falla sin efectos.
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc_panel),
            hInstance: GetModuleHandleW(std::ptr::null()),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: clase.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassExW(&wc);
    }
}

// ------------------------------------------------------------------ comportamiento

impl Panel {
    fn s(&self, v: f32) -> i32 {
        (v * self.esc).round() as i32
    }

    fn invalidar(&self) {
        // SAFETY: ventana viva.
        unsafe { InvalidateRect(self.h, std::ptr::null(), 0) };
    }

    fn tam_cliente(&self) -> (i32, i32) {
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        // SAFETY: ventana viva.
        unsafe { GetClientRect(self.h, &mut rc) };
        (rc.right - rc.left, rc.bottom - rc.top)
    }

    fn medir(&self, s: &str, f: windows_sys::Win32::Graphics::Gdi::HFONT) -> i32 {
        // SAFETY: contexto de la ventana, liberado al final.
        unsafe {
            let dc = GetDC(self.h);
            let a = dibujo::medir_en(dc, s, f);
            ReleaseDC(self.h, dc);
            a
        }
    }

    fn acento(&self) -> Color {
        if self.lista.gpu {
            tema::GPU
        } else {
            tema::RAM
        }
    }

    fn poner_intervalo(&mut self, ms: u32) {
        self.intervalo_actual = ms;
        // SAFETY: ventana viva; el temporizador se sustituye si ya existía.
        unsafe { SetTimer(self.h, T_REFRESCO, ms, None) };
    }

    fn colocar(&mut self) {
        let (w, h) = self.tam_cliente();
        let esc = self.esc;
        let s = move |v: f32| (v * esc).round() as i32;
        let pad = s(22.0);
        let z = &mut self.z;
        z.admin = Rect::new(w - pad - s(236.0), pad + s(1.0), s(236.0), s(36.0));
        let (cy, ch, hueco) = (pad + s(58.0), s(116.0), s(14.0));
        let sis_w = s(250.0);
        let cw = (w - 2 * pad - sis_w - 2 * hueco) / 2;
        z.ram = Rect::new(pad, cy, cw, ch);
        z.vram = Rect::new(z.ram.derecha() + hueco, cy, cw, ch);
        z.sis = Rect::new(z.vram.derecha() + hueco, cy, w - pad - z.vram.derecha() - hueco, ch);
        let (ty, th) = (cy + ch + s(18.0), s(40.0));
        z.seg = Rect::new(pad, ty, s(310.0), th);
        z.busq = Rect::new(z.seg.derecha() + s(12.0), ty, s(230.0), th);
        z.chip = Rect::new(z.busq.derecha() + s(12.0), ty, s(176.0), th);
        z.fin = Rect::new(w - pad - s(240.0), ty, s(240.0), th);
        let (ly, sh) = (ty + th + s(12.0), s(36.0));
        self.lista.r = Rect::new(pad, ly, w - 2 * pad, s(100.0).max(h - ly - sh - s(4.0)));
        z.estado = Rect::new(pad, h - sh - s(2.0), w - 2 * pad, sh);
        z.intervalo = Rect::new(z.estado.derecha() - s(116.0), z.estado.y + s(4.0), s(116.0), sh - s(8.0));
    }

    fn zona_en(&self, x: i32, y: i32) -> Zona {
        let z = &self.z;
        if !self.admin && z.admin.contiene(x, y) {
            Zona::Admin
        } else if z.seg.contiene(x, y) {
            Zona::Seg(((x - z.seg.x) * 2 / z.seg.w.max(1)).clamp(0, 1) as usize)
        } else if z.busq.contiene(x, y) {
            Zona::Busqueda
        } else if z.chip.contiene(x, y) {
            Zona::Chip
        } else if z.fin.contiene(x, y) {
            Zona::Finalizar
        } else if z.intervalo.contiene(x, y) {
            Zona::Intervalo
        } else if z.vram.contiene(x, y) && self.mon.try_borrow().is_ok_and(|m| m.adaptadores().len() > 1) {
            Zona::Vram
        } else if self.lista.r.contiene(x, y) {
            Zona::Lista
        } else {
            Zona::Nada
        }
    }

    // ---------------- datos

    fn tick(&mut self) {
        if self.intervalo_actual != INTERVALOS[self.intervalo_idx] && self.intervalo_actual != 0 {
            self.poner_intervalo(INTERVALOS[self.intervalo_idx]);
        }
        // SAFETY: ventana viva.
        if unsafe { IsIconic(self.h) } != 0 {
            return; // minimizado: no se muestrea nada
        }
        if let Ok(mut m) = self.mon.try_borrow_mut() {
            m.refrescar();
            let ram = if m.ram_total() > 0 { m.ram_usada() as f32 / m.ram_total() as f32 } else { 0.0 };
            empujar(&mut self.hist_ram, ram);
            empujar(&mut self.hist_cpu, m.cpu_pct() / 100.0);
            let ads = m.adaptadores();
            while self.hist_vram.len() < ads.len() {
                self.hist_vram.push([0.0; HIST]);
            }
            for (i, a) in ads.iter().enumerate() {
                empujar(&mut self.hist_vram[i], if a.total > 0 { a.usada as f32 / a.total as f32 } else { 0.0 });
            }
            if self.n_hist < HIST {
                self.n_hist += 1;
            }
        }
        self.reconstruir();
        if self.estado.as_ref().is_some_and(|e| Instant::now() > e.2) {
            self.estado = None;
        }
        self.invalidar();
    }

    fn reconstruir(&mut self) {
        let consulta = self.busqueda.texto();
        let q = consulta.trim().to_string();
        let filas = {
            let Ok(m) = self.mon.try_borrow() else { return };
            let o = filas::Opciones {
                gpu: self.lista.gpu,
                agrupar: self.lista.agrupada,
                consulta: &q,
                columna: self.lista.col,
                desc: self.lista.desc,
                desplegadas: &self.lista.desplegadas,
            };
            let f = filas::construir(m.procesos(), &o);
            let (t, s) = if !q.is_empty() {
                (format!("Nada coincide con “{q}”"), "Prueba con otro nombre o PID")
            } else if self.lista.gpu && !m.gpu_disponible() {
                ("Contadores de GPU no disponibles".into(), "Windows no expone el uso de memoria gráfica por proceso en este equipo")
            } else if self.lista.gpu {
                ("Ningún proceso está usando la memoria gráfica".into(), "Abre un juego, navegador o editor de video para verlo aquí")
            } else {
                ("Sin procesos".into(), "")
            };
            self.lista.vacio_titulo = t;
            self.lista.vacio_sub = s.into();
            f
        };
        if self.lista.poner_filas(filas, self.raton) {
            self.desarmar();
            self.actualizar_boton();
        }
        if !self.armado {
            self.actualizar_boton();
        }
    }

    fn busqueda_cambio(&mut self) {
        self.reconstruir();
        self.lista.arriba_del_todo();
        self.invalidar();
    }

    fn poner_modo(&mut self, gpu: bool) {
        if self.lista.gpu == gpu {
            return;
        }
        self.lista.gpu = gpu;
        self.lista.col = if gpu { Columna::Vram } else { Columna::Ram };
        self.lista.desc = true;
        self.reconstruir();
        self.lista.arriba_del_todo();
        self.invalidar();
    }

    fn alternar_agrupar(&mut self) {
        self.lista.agrupada = !self.lista.agrupada;
        self.lista.limpiar_seleccion();
        self.reconstruir();
        self.actualizar_boton();
        self.ajustes.agrupar = self.lista.agrupada;
        self.diferidas.push(Diferida::Aviso);
        self.invalidar();
    }

    fn siguiente_intervalo(&mut self) {
        self.intervalo_idx = (self.intervalo_idx + 1) % INTERVALOS.len();
        self.poner_intervalo(INTERVALOS[self.intervalo_idx]);
        self.ajustes.intervalo_ms = INTERVALOS[self.intervalo_idx];
        self.diferidas.push(Diferida::Aviso);
        self.invalidar();
    }

    fn guardar_geometria(&mut self) {
        // SAFETY: ventana viva.
        if unsafe { IsIconic(self.h) != 0 || IsZoomed(self.h) != 0 } {
            return;
        }
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        // SAFETY: ventana viva.
        unsafe { GetWindowRect(self.h, &mut rc) };
        let (x, y, an, al) = (rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top);
        let a = &mut self.ajustes;
        if (a.x, a.y, a.ancho, a.alto) != (x, y, an, al) {
            (a.x, a.y, a.ancho, a.alto) = (x, y, an, al);
            self.diferidas.push(Diferida::Aviso);
        }
    }

    // ---------------- finalizar

    fn objetivos(&self, arbol: bool) -> Vec<u32> {
        let pids: Vec<u32> = self.lista.seleccionadas().iter().flat_map(|f| f.pids.iter().copied()).collect();
        self.mon.try_borrow().map(|m| m.resolver_objetivos(&pids, arbol)).unwrap_or_default()
    }

    fn actualizar_boton(&mut self) {
        if self.armado {
            return;
        }
        self.fin_estilo = Estilo::Tinte;
        if self.lista.seleccionadas().is_empty() {
            self.fin_activo = false;
            self.fin_texto = "Finalizar".into();
            return;
        }
        let n = self.objetivos(false).len();
        self.fin_activo = n > 0;
        self.fin_texto = match n {
            0 => "Protegido".into(),
            1 => "Finalizar proceso".into(),
            _ => format!("Finalizar {n} procesos"),
        };
    }

    fn desarmar(&mut self) {
        if !self.armado {
            return;
        }
        self.armado = false;
        // SAFETY: ventana viva.
        unsafe { KillTimer(self.h, T_ARMADO) };
    }

    fn armar_o_finalizar(&mut self) {
        if self.lista.seleccionadas().is_empty() {
            return;
        }
        let t = self.objetivos(false); // solo lo seleccionado, nada más
        if t.is_empty() {
            self.poner_estado("Proceso protegido del sistema: finalizarlo podría colgar o reiniciar Windows", tema::AVISO, 5);
            return;
        }
        if !self.armado {
            self.armado = true;
            self.fin_estilo = Estilo::Solido;
            self.fin_texto = format!("Confirmar · {}", plural(t.len()));
            // SAFETY: ventana viva; reinicia la cuenta de 5 s.
            unsafe { SetTimer(self.h, T_ARMADO, 5000, None) };
            self.invalidar();
            return;
        }
        self.desarmar();
        self.finalizar(t);
    }

    fn finalizar(&mut self, t: Vec<u32>) {
        if t.is_empty() {
            self.poner_estado("Proceso protegido del sistema: finalizarlo podría colgar o reiniciar Windows", tema::AVISO, 5);
            return;
        }
        let r = self.mon.try_borrow_mut().map(|mut m| m.finalizar(&t)).unwrap_or_default();
        let mut libre = String::new();
        if r.ram_liberada > 0 {
            libre = format!(" · ~{} de RAM", bytes(r.ram_liberada));
        }
        if r.gpu_liberada > 0 {
            libre += &format!("{}{} de VRAM", if libre.is_empty() { " · ~" } else { " y " }, bytes(r.gpu_liberada));
        }
        if !libre.is_empty() {
            libre += " liberados";
        }
        let k = r.finalizados as usize;
        if k > 0 && r.denegados == 0 {
            self.poner_estado(&format!("✓ {} finalizado{}{libre}", plural(k), if k == 1 { "" } else { "s" }), tema::OK, 7);
        } else if k > 0 {
            self.poner_estado(&format!("✓ {} finalizados{libre} · {} requieren ejecutar como administrador", plural(k), r.denegados), tema::AVISO, 9);
        } else if r.denegados > 0 {
            let t = if self.admin {
                "Windows no permite finalizar este proceso (está protegido)"
            } else {
                "Acceso denegado: usa «Ejecutar como administrador» para finalizar este proceso"
            };
            self.poner_estado(t, tema::PELIGRO, 9);
        } else if r.protegidos > 0 {
            self.poner_estado("Proceso protegido del sistema: finalizarlo podría colgar o reiniciar Windows", tema::AVISO, 5);
        } else {
            self.poner_estado("El proceso ya había terminado", tema::TEXTO_TENUE, 4);
        }
        self.actualizar_boton();
        self.poner_intervalo(450); // refresco rápido para que desaparezca de la lista
    }

    fn poner_estado(&mut self, t: &str, c: Color, segundos: u64) {
        self.estado = Some((t.to_string(), c, Instant::now() + Duration::from_secs(segundos)));
        self.invalidar();
    }

    // ---------------- eventos de la lista y menú

    fn manejar(&mut self, e: Evento) {
        match e {
            Evento::Nada => return,
            Evento::Redibujar => {}
            Evento::Seleccion => {
                self.desarmar();
                self.actualizar_boton();
            }
            Evento::Orden | Evento::Despliegue => self.reconstruir(),
            Evento::Finalizar => self.armar_o_finalizar(),
            Evento::Menu(x, y) => {
                self.desarmar();
                self.actualizar_boton();
                self.abrir_menu(x, y);
            }
        }
        self.invalidar();
    }

    fn lista_punto_menu(&self) -> Option<(i32, i32)> {
        self.lista.punto_menu()
    }

    fn abrir_menu(&mut self, x: i32, y: i32) {
        let filas = self.lista.seleccionadas();
        let Some(primera) = filas.first() else { return };
        let (n_filas, clave, desplegable, desplegada, cantidad, visible, ruta, pid) = (
            filas.len(),
            primera.clave.clone(),
            primera.desplegable,
            primera.desplegada,
            primera.cantidad,
            primera.visible.clone(),
            primera.ruta.clone(),
            primera.pid,
        );
        let (arbol, plano) = (self.objetivos(true), self.objetivos(false));
        let un_grupo = n_filas == 1 && desplegable;
        let mut el = Vec::new();
        if un_grupo {
            let t = if desplegada { "Ocultar sus procesos".to_string() } else { format!("Ver sus {cantidad} procesos uno por uno") };
            el.push(Elemento::nuevo(t, Some("Enter"), false, true, Some(Accion::Desplegar)));
            el.push(Elemento::separador());
        }
        if plano.is_empty() {
            el.push(Elemento::nuevo("Protegido: proceso crítico del sistema", None, false, false, None));
        } else {
            let t = if un_grupo {
                format!("Finalizar las {} instancias de {visible}", plano.len())
            } else if plano.len() == 1 {
                "Finalizar este proceso".into()
            } else {
                format!("Finalizar {}", plural(plano.len()))
            };
            el.push(Elemento::nuevo(t, Some("Supr"), true, true, Some(Accion::Finalizar)));
            if arbol.len() > plano.len() {
                el.push(Elemento::nuevo(
                    format!("Finalizar también sus subprocesos ({})", plural(arbol.len())),
                    None,
                    true,
                    true,
                    Some(Accion::FinalizarArbol),
                ));
            }
        }
        el.push(Elemento::separador());
        el.push(Elemento::nuevo("Abrir ubicación del archivo", None, false, ruta.is_some(), Some(Accion::AbrirUbicacion)));
        el.push(Elemento::nuevo("Copiar ruta", None, false, ruta.is_some(), Some(Accion::CopiarRuta)));
        let mut linea = None;
        if n_filas == 1 && cantidad == 1 {
            el.push(Elemento::nuevo(format!("Copiar PID ({pid})"), None, false, true, Some(Accion::CopiarPid)));
            linea = self.mon.try_borrow_mut().ok().and_then(|mut m| m.linea_comandos(pid).map(str::to_string)).filter(|l| !l.is_empty());
            if linea.is_some() {
                el.push(Elemento::nuevo("Copiar línea de comandos", None, false, true, Some(Accion::CopiarLinea)));
            }
        }
        self.ctx = Some(CtxMenu { clave, ruta, pid, linea });
        let mut p = POINT { x, y };
        // SAFETY: ventana viva y punto local.
        unsafe { ClientToScreen(self.h, &mut p) };
        menu::mostrar(self.h, p.x, p.y, el, self.f, self.dpi);
    }

    fn accion_menu(&mut self, a: Accion) {
        let Some(ctx) = self.ctx.take() else { return };
        match a {
            Accion::Desplegar => {
                let e = self.lista.alternar_clave(&ctx.clave);
                self.manejar(e);
            }
            Accion::Finalizar => {
                let t = self.objetivos(false);
                self.finalizar(t);
            }
            Accion::FinalizarArbol => {
                let t = self.objetivos(true);
                self.finalizar(t);
            }
            Accion::AbrirUbicacion => {
                if let Some(r) = ctx.ruta {
                    self.diferidas.push(Diferida::Explorador(r));
                }
            }
            Accion::CopiarRuta => {
                if let Some(r) = ctx.ruta {
                    extra::copiar(self.h, &r);
                }
            }
            Accion::CopiarPid => {
                extra::copiar(self.h, &ctx.pid.to_string());
            }
            Accion::CopiarLinea => {
                if let Some(l) = ctx.linea {
                    extra::copiar(self.h, &l);
                }
            }
        }
        self.invalidar();
    }

    // ---------------- búsqueda

    fn reiniciar_cursor(&mut self) {
        self.cursor_visible = true;
        // SAFETY: ventana viva.
        unsafe {
            if self.foco == Foco::Busqueda && self.activo {
                SetTimer(self.h, T_CURSOR, GetCaretBlinkTime().clamp(200, 2000), None);
            } else {
                KillTimer(self.h, T_CURSOR);
            }
        }
    }

    fn poner_foco(&mut self, f: Foco) {
        if self.foco != f {
            self.foco = f;
            self.reiniciar_cursor();
            self.invalidar();
        }
    }

    /// Posición (en caracteres) más cercana a la x de la ventana dentro del campo.
    fn posicion_en(&self, x: i32) -> usize {
        let base = self.z.busq.x + self.s(36.0) - self.busq_desp;
        let n = self.busqueda.largo();
        let mut mejor = (0usize, i32::MAX);
        let dc_ancho = |i: usize| self.medir(&self.busqueda.prefijo(i), self.f.cuerpo);
        for i in 0..=n {
            let d = (base + dc_ancho(i) - x).abs();
            if d < mejor.1 {
                mejor = (i, d);
            }
        }
        mejor.0
    }

    fn tecla_busqueda(&mut self, vk: u16, ctrl: bool, mayus: bool) {
        let mut cambio = false;
        match vk {
            VK_LEFT => self.busqueda.izquierda(mayus, ctrl),
            VK_RIGHT => self.busqueda.derecha(mayus, ctrl),
            VK_HOME => self.busqueda.mover(0, mayus),
            VK_END => self.busqueda.mover(usize::MAX, mayus),
            VK_BACK => cambio = self.busqueda.borrar(true, ctrl),
            VK_DELETE => cambio = self.busqueda.borrar(false, ctrl),
            0x41 if ctrl => self.busqueda.seleccionar_todo(),
            0x43 | 0x58 if ctrl => {
                let t = self.busqueda.seleccionado();
                if !t.is_empty() {
                    extra::copiar(self.h, &t);
                    if vk == 0x58 {
                        cambio = self.busqueda.borrar(true, false);
                    }
                }
            }
            0x56 if ctrl => {
                if let Some(t) = extra::pegar(self.h) {
                    cambio = self.busqueda.insertar(&t);
                }
            }
            VK_ESCAPE => {
                if !self.busqueda.vacio() {
                    cambio = self.busqueda.limpiar();
                } else {
                    self.poner_foco(Foco::Lista);
                }
            }
            VK_RETURN | VK_DOWN => self.poner_foco(Foco::Lista),
            _ => return,
        }
        self.reiniciar_cursor();
        if cambio {
            self.busqueda_cambio();
        }
        self.invalidar();
    }

    // ---------------- pintado

    fn pintar(&mut self, l: &mut Lienzo) {
        let f = self.f;
        let esc = self.esc;
        let s = move |v: f32| (v * esc).round() as i32;
        let (w, _) = (l.ancho, l.alto);
        l.limpiar(tema::FONDO);
        let pad = s(22.0);

        // Título
        if let Some(img) = &self.logo {
            img.pintar(l, Rect::new(pad, pad, s(38.0), s(38.0)));
        }
        let tx = pad + s(52.0);
        l.texto("Purga", f.titulo, Rect::new(tx, pad - s(3.0), s(300.0), s(26.0)), tema::TEXTO, Alin::MEDIO);
        l.texto(
            "Qué ocupa tu RAM y tu memoria gráfica, y fin a lo que sobra",
            f.pequena,
            Rect::new(tx, pad + s(22.0), s(600.0), s(18.0)),
            tema::TEXTO_TENUE,
            Alin::MEDIO,
        );
        if self.admin {
            let t = "Administrador";
            let tw = l.medir(t, f.cuerpo_semi);
            let b = Rect::new(w - pad - tw - s(46.0), pad + s(4.0), tw + s(46.0), s(30.0));
            l.redondo(b, s(15.0) as f32, mezclar(tema::FONDO, tema::OK, 0.12));
            l.borde_redondo(b, s(15.0) as f32, mezclar(tema::FONDO, tema::OK, 0.35), 1.0);
            l.texto(G_ESCUDO, f.glifo, Rect::new(b.x + s(14.0), b.y, s(16.0), b.h), tema::OK, Alin::MEDIO);
            l.texto(t, f.cuerpo_semi, Rect::new(b.x + s(36.0), b.y, tw + 2, b.h), tema::OK, Alin::MEDIO);
        } else {
            self.boton(l, self.z.admin, "Ejecutar como administrador", Some(G_ESCUDO), tema::AVISO, Estilo::Fantasma, true, Zona::Admin);
        }

        // Tarjetas
        let mon = self.mon.clone();
        let mut guard = mon.try_borrow_mut().ok();
        if let Some(m) = guard.as_deref() {
            if m.ram_total() > 0 {
                let rr = m.ram_usada() as f32 / m.ram_total() as f32;
                self.tarjeta(
                    l,
                    self.z.ram,
                    "MEMORIA RAM",
                    tema::RAM,
                    &gb(m.ram_usada()),
                    &format!(" / {}", gb(m.ram_total())),
                    &format!("{:.0} %", rr * 100.0),
                    rr,
                    &format!("{} disponibles", gb(m.ram_total() - m.ram_usada())),
                    Some(&self.hist_ram),
                    None,
                );
            }
            let ads = m.adaptadores();
            if !ads.is_empty() {
                let ai = self.adaptador % ads.len();
                let a = &ads[ai];
                let vr = if a.total > 0 { a.usada as f32 / a.total as f32 } else { 0.0 };
                let sub = format!("Compartida {} · Uso GPU {:.0} %", bytes(a.compartida), a.uso_pct);
                self.tarjeta(
                    l,
                    self.z.vram,
                    &format!("MEMORIA GRÁFICA · {}", a.nombre.to_uppercase()),
                    tema::GPU,
                    &gb(a.usada),
                    &if a.total > 0 { format!(" / {}", gb(a.total)) } else { String::new() },
                    &if a.total > 0 { format!("{:.0} %", vr * 100.0) } else { String::new() },
                    vr,
                    &sub,
                    self.hist_vram.get(ai),
                    (ads.len() > 1).then(|| format!("{}/{}", ai + 1, ads.len())),
                );
            } else {
                self.tarjeta(l, self.z.vram, "MEMORIA GRÁFICA", tema::GPU, "—", "", "", 0.0, "No se detectó información de la GPU", None, None);
            }
            self.tarjeta(
                l,
                self.z.sis,
                "SISTEMA",
                tema::CPU,
                &m.num_procesos().to_string(),
                " procesos",
                &format!("CPU {:.0} %", m.cpu_pct()),
                m.cpu_pct() / 100.0,
                &format!("Purga usa {} de RAM", bytes(m.ram_propia())),
                Some(&self.hist_cpu),
                None,
            );
        }

        // Barra de herramientas
        self.segmentado(l);
        self.caja_busqueda(l);
        self.chip(l);
        let (ft, fe, fa) = (self.fin_texto.clone(), self.fin_estilo, self.fin_activo);
        self.boton(l, self.z.fin, &ft, Some(G_FINALIZAR), tema::PELIGRO, fe, fa, Zona::Finalizar);

        // Lista
        self.lista.pintar(l, &f, guard.as_deref_mut());
        drop(guard);

        // Barra de estado
        let e = self.z.estado;
        let r = Rect::new(e.x + s(4.0), e.y, e.w - s(140.0), e.h);
        match &self.estado {
            Some((t, c, _)) => l.texto(t, f.cuerpo_semi, r, *c, Alin::MEDIO),
            None => l.texto(
                "Doble clic o ›  ver cada proceso     Supr  finalizar selección     Ctrl+clic  varios     Clic derecho  más opciones",
                f.pequena,
                r,
                tema::TEXTO_DEBIL,
                Alin::MEDIO,
            ),
        }
        let it = format!("Cada {} s", INTERVALOS[self.intervalo_idx] / 1000);
        self.boton(l, self.z.intervalo, &it, Some(G_REFRESCAR), tema::TEXTO, Estilo::Fantasma, true, Zona::Intervalo);
    }

    #[allow(clippy::too_many_arguments)]
    fn boton(&self, l: &mut Lienzo, r: Rect, texto: &str, glifo: Option<&str>, acento: Color, estilo: Estilo, activo: bool, zona: Zona) {
        let s = |v: f32| self.s(v);
        let hover = activo && self.hover == zona && (self.pulsado == Zona::Nada || self.pulsado == zona);
        let abajo = activo && hover && self.pulsado == zona;
        let (fondo, borde, fg) = if !activo {
            (tema::SUPERFICIE, tema::BORDE, tema::TEXTO_DEBIL)
        } else {
            match estilo {
                Estilo::Solido => {
                    let b = if abajo {
                        mezclar(acento, NEGRO, 0.2)
                    } else if hover {
                        mezclar(acento, BLANCO, 0.12)
                    } else {
                        acento
                    };
                    (b, b, BLANCO)
                }
                Estilo::Tinte => (
                    mezclar(tema::SUPERFICIE, acento, if abajo { 0.34 } else if hover { 0.24 } else { 0.14 }),
                    mezclar(tema::SUPERFICIE, acento, if hover { 0.75 } else { 0.45 }),
                    mezclar(acento, BLANCO, 0.3),
                ),
                Estilo::Fantasma => (
                    if abajo {
                        tema::BORDE
                    } else if hover {
                        tema::SUPERFICIE2
                    } else {
                        tema::SUPERFICIE
                    },
                    tema::BORDE,
                    if hover { tema::TEXTO } else { tema::TEXTO_TENUE },
                ),
            }
        };
        l.redondo(r, s(8.0) as f32, fondo);
        l.borde_redondo(r, s(8.0) as f32, borde, 1.0);
        let tw = l.medir(texto, self.f.cuerpo_semi);
        let gw = if glifo.is_some() { s(16.0) + s(8.0) } else { 0 };
        let mut x = r.x + (r.w - tw - gw) / 2;
        if let Some(g) = glifo {
            l.texto(g, self.f.glifo, Rect::new(x, r.y, s(16.0), r.h), fg, Alin::CENTRO | Alin::MEDIO);
            x += gw;
        }
        l.texto(texto, self.f.cuerpo_semi, Rect::new(x, r.y, tw + 2, r.h), fg, Alin::MEDIO);
    }

    fn segmentado(&self, l: &mut Lienzo) {
        let s = |v: f32| self.s(v);
        let r = self.z.seg;
        l.redondo(r, s(10.0) as f32, tema::SUPERFICIE);
        l.borde_redondo(r, s(10.0) as f32, tema::BORDE, 1.0);
        let items = [("Memoria RAM", tema::RAM), ("Memoria gráfica", tema::GPU)];
        let seg_w = (r.w - s(8.0)) as f32 / 2.0;
        let sel = usize::from(self.lista.gpu);
        for (i, (t, acc)) in items.into_iter().enumerate() {
            let sr = Rect::new(r.x + s(4.0) + (i as f32 * seg_w) as i32, r.y + s(4.0), seg_w as i32, r.h - s(8.0));
            let mut fg = tema::TEXTO_TENUE;
            if i == sel {
                l.redondo(sr, s(7.0) as f32, mezclar(tema::SUPERFICIE, acc, 0.17));
                l.borde_redondo(sr, s(7.0) as f32, mezclar(tema::SUPERFICIE, acc, 0.5), 1.0);
                fg = mezclar(acc, BLANCO, 0.45);
            } else if self.hover == Zona::Seg(i) {
                l.redondo(sr, s(7.0) as f32, tema::SUPERFICIE2);
                fg = tema::TEXTO;
            }
            let tw = l.medir(t, self.f.cuerpo_semi);
            let (punto, hueco) = (s(7.0), s(8.0));
            let x = sr.x + (sr.w - tw - punto - hueco) / 2;
            let c = if i == sel { acc } else { mezclar(tema::SUPERFICIE, acc, 0.45) };
            l.circulo(x as f32 + punto as f32 / 2.0, sr.y as f32 + sr.h as f32 / 2.0, punto as f32 / 2.0, c);
            l.texto(t, self.f.cuerpo_semi, Rect::new(x + punto + hueco, sr.y, tw + 2, sr.h), fg, Alin::MEDIO);
        }
    }

    fn chip(&self, l: &mut Lienzo) {
        let s = |v: f32| self.s(v);
        let r = self.z.chip;
        let hover = self.hover == Zona::Chip;
        let chk = self.lista.agrupada;
        let acc = self.acento();
        l.redondo(r, s(10.0) as f32, if hover { tema::SUPERFICIE2 } else { tema::SUPERFICIE });
        l.borde_redondo(r, s(10.0) as f32, tema::BORDE, 1.0);
        let pista = Rect::new(r.x + s(12.0), r.y + (r.h - s(18.0)) / 2, s(32.0), s(18.0));
        l.redondo(pista, pista.h as f32 / 2.0, if chk { mezclar(tema::SUPERFICIE, acc, 0.75) } else { tema::BORDE });
        let k = (pista.h - s(6.0)) as f32;
        let kx = if chk { (pista.derecha() - s(3.0)) as f32 - k } else { (pista.x + s(3.0)) as f32 };
        l.circulo(kx + k / 2.0, pista.y as f32 + s(3.0) as f32 + k / 2.0, k / 2.0, if chk { BLANCO } else { tema::TEXTO_TENUE });
        let tx = pista.derecha() + s(10.0);
        l.texto(
            "Agrupar por app",
            self.f.cuerpo_semi,
            Rect::new(tx, r.y, r.derecha() - tx - s(4.0), r.h),
            if chk || hover { tema::TEXTO } else { tema::TEXTO_TENUE },
            Alin::MEDIO,
        );
    }

    fn caja_busqueda(&mut self, l: &mut Lienzo) {
        let esc = self.esc;
        let s = move |v: f32| (v * esc).round() as i32;
        let r = self.z.busq;
        let foco = self.foco == Foco::Busqueda;
        let acc = self.acento();
        l.redondo(r, s(10.0) as f32, tema::SUPERFICIE);
        l.borde_redondo(r, s(10.0) as f32, if foco { mezclar(tema::SUPERFICIE, acc, 0.7) } else { tema::BORDE }, 1.0);
        l.texto(G_LUPA, self.f.glifo, Rect::new(r.x + s(12.0), r.y, s(16.0), r.h), if foco { acc } else { tema::TEXTO_DEBIL }, Alin::CENTRO | Alin::MEDIO);
        let campo = Rect::new(r.x + s(36.0), r.y, r.w - s(48.0), r.h);
        let alto_txt = s(17.0);
        let ytxt = r.y + (r.h - alto_txt) / 2;
        let x_cursor = l.medir(&self.busqueda.prefijo(self.busqueda.cursor), self.f.cuerpo);
        // Desplaza el texto para que el cursor quede siempre a la vista.
        let vista = campo.w - 2;
        if x_cursor - self.busq_desp > vista {
            self.busq_desp = x_cursor - vista;
        } else if x_cursor < self.busq_desp {
            self.busq_desp = x_cursor;
        }
        let total = l.medir(&self.busqueda.texto(), self.f.cuerpo);
        self.busq_desp = self.busq_desp.min((total - vista).max(0));
        let x0 = campo.x - self.busq_desp;
        l.recortar(campo);
        if self.busqueda.vacio() {
            l.texto("Buscar proceso o PID…", self.f.cuerpo, campo, tema::TEXTO_DEBIL, Alin::MEDIO);
        } else {
            if let (Some((a, b)), true) = (self.busqueda.seleccion(), foco) {
                let xa = l.medir(&self.busqueda.prefijo(a), self.f.cuerpo);
                let xb = l.medir(&self.busqueda.prefijo(b), self.f.cuerpo);
                l.rect(Rect::new(x0 + xa, ytxt, xb - xa, alto_txt), mezclar(tema::SUPERFICIE, acc, 0.35));
            }
            extra::texto_crudo(l, &self.busqueda.texto(), self.f.cuerpo, x0, campo, tema::TEXTO);
        }
        if foco && self.activo && self.cursor_visible {
            l.rect(Rect::new(x0 + x_cursor, ytxt, s(1.0).max(1), alto_txt), tema::TEXTO);
        }
        l.quitar_recorte();
    }

    #[allow(clippy::too_many_arguments)]
    fn tarjeta(
        &self,
        l: &mut Lienzo,
        r: Rect,
        etiqueta: &str,
        acento: Color,
        grande: &str,
        sufijo: &str,
        pct: &str,
        ratio: f32,
        sub: &str,
        hist: Option<&[f32; HIST]>,
        esquina: Option<String>,
    ) {
        let s = |v: f32| self.s(v);
        let f = &self.f;
        l.redondo(r, s(14.0) as f32, tema::SUPERFICIE);
        l.borde_redondo(r, s(14.0) as f32, tema::BORDE, 1.0);

        // Mini-gráfica del historial
        if let Some(h) = hist.filter(|_| self.n_hist > 1) {
            // A la derecha de la cifra grande y por encima del subtítulo, para no taparlos.
            let cifra = r.x + s(18.0) + l.medir(grande, f.grande) + s(4.0) + l.medir(sufijo, f.cuerpo) + s(14.0);
            let gx = (r.x as f32 + r.w as f32 * 0.40).max(cifra as f32);
            let gy = (r.y + s(40.0)) as f32;
            let (gw, gh) = ((r.derecha() - s(18.0)) as f32 - gx, s(32.0) as f32);
            let n = self.n_hist;
            if gw >= s(40.0) as f32 {
            let paso = gw / (HIST - 1) as f32;
            let fondo = gy + gh;
            let pts: Vec<(f32, f32)> = (0..n).map(|i| (gx + gw - (n - 1 - i) as f32 * paso, fondo - h[HIST - n + i] * gh)).collect();
            extra::area_degradada(l, &pts, fondo, gy, fondo, dibujo::alfa(acento, 60), dibujo::alfa(acento, 0));
            l.polilinea(&pts, 1.5 * self.esc, dibujo::alfa(acento, 190));
            }
        }

        let x = r.x + s(18.0);
        let punto = s(7.0) as f32;
        l.circulo(x as f32 + punto / 2.0, (r.y + s(21.0)) as f32 + punto / 2.0, punto / 2.0, acento);
        let mut esquina_w = 0;
        if let Some(t) = esquina {
            let tw = l.medir(&t, f.pequena);
            esquina_w = tw + s(40.0);
            let cr = Rect::new(r.derecha() - s(18.0) - s(56.0) - esquina_w - s(8.0), r.y + s(14.0), esquina_w, s(22.0));
            let hover = self.hover == Zona::Vram;
            l.redondo(cr, s(11.0) as f32, if hover { tema::BORDE } else { tema::SUPERFICIE2 });
            l.texto(&t, f.pequena, Rect::new(cr.x + s(10.0), cr.y, tw + 2, cr.h), tema::TEXTO_TENUE, Alin::MEDIO);
            l.texto(G_CAMBIAR, f.glifo_peq, Rect::new(cr.x + s(10.0) + tw + s(6.0), cr.y, s(14.0), cr.h), tema::TEXTO_TENUE, Alin::MEDIO);
            esquina_w += s(8.0);
        }
        l.texto(etiqueta, f.etiqueta, Rect::new(x + s(14.0), r.y + s(13.0), r.w - s(110.0) - esquina_w, s(22.0)), tema::TEXTO_TENUE, Alin::MEDIO);
        l.texto(pct, f.cuerpo_semi, Rect::new(r.derecha() - s(18.0) - s(56.0), r.y + s(13.0), s(56.0), s(22.0)), mezclar(acento, BLANCO, 0.3), Alin::DER | Alin::MEDIO);

        let bw = l.medir(grande, f.grande);
        let br = Rect::new(x, r.y + s(38.0), bw + s(4.0), s(36.0));
        l.texto(grande, f.grande, br, tema::TEXTO, Alin::ABAJO);
        l.texto(sufijo, f.cuerpo, Rect::new(br.derecha(), br.y, s(160.0), br.h - s(4.0)), tema::TEXTO_TENUE, Alin::ABAJO);
        l.texto(sub, f.pequena, Rect::new(x, r.y + s(76.0), r.w - s(36.0), s(18.0)), tema::TEXTO_TENUE, Alin::MEDIO);

        let barra = Rect::new(x, r.abajo() - s(17.0), r.w - s(36.0), s(5.0));
        l.redondo(barra, barra.h as f32 / 2.0, tema::SUPERFICIE2);
        if ratio > 0.0 {
            let c = if ratio > 0.9 {
                tema::PELIGRO
            } else if ratio > 0.75 {
                tema::AVISO
            } else {
                acento
            };
            let ancho = ((barra.w as f32 * ratio.min(1.0)) as i32).max(barra.h);
            l.redondo(Rect::new(barra.x, barra.y, ancho, barra.h), barra.h as f32 / 2.0, c);
        }
    }

    // ---------------- mensajes

    fn mensaje(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let x = (lp & 0xFFFF) as i16 as i32;
        let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
        match msg {
            WM_ERASEBKGND => Some(1),
            WM_PAINT => {
                // SAFETY: par BeginPaint/EndPaint sobre esta ventana.
                unsafe {
                    let mut ps: PAINTSTRUCT = std::mem::zeroed();
                    let dc = BeginPaint(self.h, &mut ps);
                    let (an, al) = self.tam_cliente();
                    let mut l = Lienzo::nuevo(dc, an, al, self.dpi);
                    self.pintar(&mut l);
                    l.volcar(dc);
                    drop(l);
                    EndPaint(self.h, &ps);
                }
                Some(0)
            }
            WM_SIZE => {
                if wp as u32 == SIZE_MINIMIZED {
                    self.minimizado = true;
                } else {
                    self.colocar();
                    if std::mem::take(&mut self.minimizado) {
                        self.tick(); // al volver, datos frescos
                    }
                    self.invalidar();
                }
                None
            }
            WM_GETMINMAXINFO => {
                // SAFETY: lParam apunta a la MINMAXINFO que pasa el sistema.
                let mm = unsafe { &mut *(lp as *mut MINMAXINFO) };
                mm.ptMinTrackSize = POINT { x: self.s(1080.0), y: self.s(640.0) };
                Some(0)
            }
            WM_DPICHANGED => {
                self.dpi = ((wp & 0xFFFF) as u32).max(96);
                self.esc = self.dpi as f32 / 96.0;
                self.lista.esc = self.esc;
                self.f.borrar();
                self.f = Fuentes::crear(self.dpi);
                menu::cerrar();
                // SAFETY: lParam apunta al rectángulo sugerido por el sistema.
                unsafe {
                    let rc = &*(lp as *const RECT);
                    SetWindowPos(self.h, null_mut(), rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                self.colocar();
                self.invalidar();
                Some(0)
            }
            WM_EXITSIZEMOVE => {
                self.guardar_geometria();
                None
            }
            WM_ACTIVATE => {
                self.activo = (wp & 0xFFFF) as u32 != WA_INACTIVE;
                if !self.activo {
                    menu::cerrar();
                }
                self.reiniciar_cursor();
                self.invalidar();
                None
            }
            WM_TIMER => {
                match wp {
                    T_REFRESCO => self.tick(),
                    T_ARMADO => {
                        // SAFETY: ventana viva.
                        unsafe { KillTimer(self.h, T_ARMADO) };
                        self.desarmar();
                        self.armado = false;
                        self.actualizar_boton();
                        self.invalidar();
                    }
                    T_CURSOR => {
                        self.cursor_visible = !self.cursor_visible;
                        let r = self.z.busq.win();
                        // SAFETY: ventana viva y rectángulo local.
                        unsafe { InvalidateRect(self.h, &r, 0) };
                    }
                    _ => {}
                }
                Some(0)
            }
            WM_SETCURSOR => {
                if (lp & 0xFFFF) as u32 != HTCLIENT {
                    return None;
                }
                let mut p = POINT { x: 0, y: 0 };
                // SAFETY: punto local; ventana viva.
                unsafe {
                    GetCursorPos(&mut p);
                    ScreenToClient(self.h, &mut p);
                }
                let c = match self.zona_en(p.x, p.y) {
                    Zona::Busqueda => IDC_IBEAM,
                    Zona::Lista if self.lista.sobre_cabecera(p.x, p.y) => IDC_HAND,
                    Zona::Lista | Zona::Nada => IDC_ARROW,
                    _ => IDC_HAND,
                };
                // SAFETY: cursor del sistema.
                unsafe { SetCursor(LoadCursorW(null_mut(), c)) };
                Some(1)
            }
            WM_MOUSEMOVE => {
                if !self.rastreando {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.h, dwHoverTime: 0 };
                    // SAFETY: estructura con su tamaño.
                    unsafe { TrackMouseEvent(&mut t) };
                    self.rastreando = true;
                }
                self.raton = Some((x, y));
                let mut redibujar = false;
                if self.arrastre_busq {
                    let p = self.posicion_en(x);
                    self.busqueda.mover(p, true);
                    redibujar = true;
                }
                let z = self.zona_en(x, y);
                if z != self.hover {
                    self.hover = z;
                    redibujar = true;
                }
                if self.lista.mover(x, y) != Evento::Nada {
                    redibujar = true;
                }
                if redibujar {
                    self.invalidar();
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                self.rastreando = false;
                self.raton = None;
                self.hover = Zona::Nada;
                self.lista.salir();
                self.invalidar();
                Some(0)
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN => {
                let derecho = msg == WM_RBUTTONDOWN;
                let (ctrl, mayus) = teclas();
                let z = self.zona_en(x, y);
                match z {
                    Zona::Lista => {
                        self.poner_foco(Foco::Lista);
                        let e = self.lista.abajo(x, y, derecho, ctrl, mayus);
                        if self.lista.arrastrando() {
                            // SAFETY: ventana viva.
                            unsafe { SetCapture(self.h) };
                        }
                        self.manejar(e);
                        if msg == WM_LBUTTONDBLCLK && !matches!(e, Evento::Despliegue) {
                            let e = self.lista.doble(x, y);
                            self.manejar(e);
                        }
                    }
                    Zona::Busqueda if !derecho => {
                        self.poner_foco(Foco::Busqueda);
                        if msg == WM_LBUTTONDBLCLK {
                            self.busqueda.seleccionar_todo();
                        } else {
                            let p = self.posicion_en(x);
                            self.busqueda.mover(p, mayus);
                            self.arrastre_busq = true;
                            // SAFETY: ventana viva.
                            unsafe { SetCapture(self.h) };
                        }
                        self.reiniciar_cursor();
                        self.invalidar();
                    }
                    Zona::Nada | Zona::Busqueda => {}
                    _ if !derecho => {
                        self.pulsado = z;
                        // SAFETY: ventana viva.
                        unsafe { SetCapture(self.h) };
                        self.invalidar();
                    }
                    _ => {}
                }
                Some(0)
            }
            WM_LBUTTONUP => {
                // SAFETY: ventana viva.
                unsafe {
                    if GetCapture() == self.h {
                        ReleaseCapture();
                    }
                }
                self.arrastre_busq = false;
                let e = self.lista.soltar();
                self.manejar(e);
                let p = std::mem::replace(&mut self.pulsado, Zona::Nada);
                let z = self.zona_en(x, y);
                if p != Zona::Nada && p.mismo(z) {
                    self.clic(z);
                }
                self.invalidar();
                Some(0)
            }
            WM_CAPTURECHANGED => {
                if lp as HWND != self.h {
                    self.arrastre_busq = false;
                    self.pulsado = Zona::Nada;
                    let e = self.lista.soltar();
                    self.manejar(e);
                    self.invalidar();
                }
                Some(0)
            }
            WM_CONTEXTMENU => {
                if x == -1 && y == -1 && self.foco == Foco::Lista {
                    if let Some((mx, my)) = self.lista.punto_menu() {
                        self.abrir_menu(mx, my);
                    }
                }
                Some(0)
            }
            WM_MOUSEWHEEL => {
                let delta = ((wp >> 16) & 0xFFFF) as i16 as i32;
                let mut p = POINT { x, y };
                // SAFETY: ventana viva y punto local.
                unsafe { ScreenToClient(self.h, &mut p) };
                let e = self.lista.rueda(delta, p.x, p.y);
                self.manejar(e);
                Some(0)
            }
            WM_KEYDOWN => {
                let vk = wp as u16;
                if menu::abierto() {
                    menu::tecla(vk);
                    return Some(0);
                }
                if vk == VK_APPS {
                    return None; // Windows manda WM_CONTEXTMENU desde el teclado
                }
                let (ctrl, mayus) = teclas();
                if ctrl && vk == 0x46 {
                    // Ctrl+F
                    self.poner_foco(Foco::Busqueda);
                    self.busqueda.seleccionar_todo();
                    self.reiniciar_cursor();
                    self.invalidar();
                } else if vk == VK_F5 {
                    self.tick();
                } else if ctrl && (vk == 0x31 || vk == 0x32) {
                    self.poner_modo(vk == 0x32);
                } else if vk == VK_TAB {
                    self.poner_foco(if self.foco == Foco::Lista { Foco::Busqueda } else { Foco::Lista });
                } else if self.foco == Foco::Busqueda {
                    self.tecla_busqueda(vk, ctrl, mayus);
                } else {
                    let e = self.lista.tecla(vk, ctrl);
                    self.manejar(e);
                }
                Some(0)
            }
            WM_CHAR => {
                if self.foco != Foco::Busqueda || menu::abierto() {
                    return Some(0);
                }
                let c = wp as u16;
                let t = if (0xD800..0xDC00).contains(&c) {
                    self.surrogado = c;
                    return Some(0);
                } else if (0xDC00..0xE000).contains(&c) {
                    String::from_utf16_lossy(&[std::mem::take(&mut self.surrogado), c])
                } else if c >= 0x20 && c != 0x7F {
                    String::from_utf16_lossy(&[c])
                } else {
                    return Some(0);
                };
                if self.busqueda.insertar(&t) {
                    self.reiniciar_cursor();
                    self.busqueda_cambio();
                }
                Some(0)
            }
            menu::WM_MENU_ACCION => {
                if let Some(a) = Accion::de(wp) {
                    self.accion_menu(a);
                }
                Some(0)
            }
            WM_DESTROY => {
                // SAFETY: ventana viva.
                unsafe {
                    KillTimer(self.h, T_REFRESCO);
                    KillTimer(self.h, T_ARMADO);
                    KillTimer(self.h, T_CURSOR);
                }
                menu::cerrar();
                Some(0)
            }
            _ => None,
        }
    }

    fn clic(&mut self, z: Zona) {
        match z {
            Zona::Admin => self.diferidas.push(Diferida::Elevar),
            Zona::Seg(i) => self.poner_modo(i == 1),
            Zona::Chip => self.alternar_agrupar(),
            Zona::Finalizar if self.fin_activo => self.armar_o_finalizar(),
            Zona::Intervalo => self.siguiente_intervalo(),
            Zona::Vram => {
                self.adaptador = self.adaptador.wrapping_add(1);
                self.invalidar();
            }
            _ => {}
        }
    }
}

// ------------------------------------------------------------------ procedimiento de ventana

unsafe extern "system" fn proc_panel(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let r = PANEL.with(|c| match c.try_borrow_mut() {
        Ok(mut g) => match g.as_mut() {
            Some(p) if p.h == h => p.mensaje(msg, wp, lp),
            _ => None,
        },
        Err(_) => None, // mensaje reentrante (p. ej. durante SetWindowPos): lo atiende Windows
    });
    ejecutar_diferidas();
    if msg == WM_NCDESTROY {
        let p = PANEL.with(|c| c.try_borrow_mut().ok().and_then(|mut g| g.take()));
        HWND_PANEL.with(|c| c.set(null_mut()));
        drop(p);
    }
    match r {
        Some(v) => v,
        None => DefWindowProcW(h, msg, wp, lp),
    }
}

/// Lo que no puede hacerse con el estado prestado: avisar al dueño, elevar, abrir el Explorador.
fn ejecutar_diferidas() {
    let (lista, h, aviso) = PANEL.with(|c| {
        let Ok(mut g) = c.try_borrow_mut() else { return (Vec::new(), null_mut(), None) };
        let Some(p) = g.as_mut() else { return (Vec::new(), null_mut(), None) };
        if p.diferidas.is_empty() {
            return (Vec::new(), p.h, None);
        }
        (std::mem::take(&mut p.diferidas), p.h, Some((p.al_cambiar.clone(), p.ajustes.clone())))
    });
    let mut avisado = false;
    for d in lista {
        match d {
            Diferida::Aviso => {
                if let (Some((f, a)), false) = (&aviso, avisado) {
                    f(a);
                    avisado = true;
                }
            }
            Diferida::Explorador(ruta) => {
                let (op, exe, arg) = (w("open"), w("explorer.exe"), w(&format!("/select,\"{ruta}\"")));
                // SAFETY: cadenas terminadas en cero.
                unsafe { ShellExecuteW(h, op.as_ptr(), exe.as_ptr(), arg.as_ptr(), std::ptr::null(), SW_SHOWNORMAL) };
            }
            Diferida::Elevar => {
                let ok = std::env::current_exe().ok().is_some_and(|exe| {
                    let (op, ruta, arg) = (w("runas"), w(&exe.to_string_lossy()), w("--panel"));
                    // SAFETY: cadenas terminadas en cero. Más de 32 = se lanzó.
                    unsafe { ShellExecuteW(h, op.as_ptr(), ruta.as_ptr(), arg.as_ptr(), std::ptr::null(), SW_SHOWNORMAL) as isize > 32 }
                });
                if ok {
                    // SAFETY: termina el bucle de mensajes de este hilo; la copia elevada abre el panel.
                    unsafe { PostQuitMessage(0) };
                } else {
                    PANEL.with(|c| {
                        if let Some(p) = c.try_borrow_mut().ok().as_mut().and_then(|g| g.as_mut()) {
                            p.poner_estado("Se canceló la elevación a administrador", tema::TEXTO_TENUE, 4);
                        }
                    });
                }
            }
        }
    }
}
