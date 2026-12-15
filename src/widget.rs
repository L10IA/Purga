//! El widget fijo del escritorio: sistema (RAM, memoria gráfica, CPU) arriba y tokens de IA debajo.
//! Clic en la tarjeta de sistema → panel de procesos. Clic en una cuenta → se despliega su ficha.
//! Se arrastra desde cualquier punto; clic derecho para el menú.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ptr::null_mut;
use std::rc::Rc;
use std::time::{Duration, Instant};

use dibujo::{alfa, crear_fuente, Alin, Lienzo, Rect};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::formato::*;
use crate::vista::{pct_5h, pct_semana, Cuenta, Grupo, Limite, Tipo, Vista};
use crate::App;

// Colores del widget (los de Tokenmeter).
const BG: u32 = 0xFF111318;
const CARD: u32 = 0xFF1B1E25;
const CARD_HOVER: u32 = 0xFF20242C;
const EDGE: u32 = 0xFF282C36;
const TRACK: u32 = 0xFF2C303B;
const TEXT: u32 = 0xFFE8EAF0;
const MUTED: u32 = 0xFF8A90A0;
const FAINT: u32 = 0xFF5F6473;
const WARN: u32 = 0xFFF0B43C;
const DANGER: u32 = 0xFFEB5757;

fn acento(t: Tipo) -> u32 {
    match t {
        Tipo::Codex => 0xFF4CC2A0,
        Tipo::Antigravity => 0xFF6E8CFF,
        Tipo::Claude => 0xFFD97757,
    }
}

// Medidas a 100 % (se escalan con la pantalla).
const W: i32 = 340;
const HEADER: i32 = 36;
const GROUP_H: i32 = 20;
const ROW_H: i32 = 56;
const CARD_H: i32 = 176;
const SYS_H: i32 = 66;
const GAP: i32 = 6;
const PAD: i32 = 10;
const HIST: usize = 60;

pub const CLASE: &str = "Purga3Widget";
pub const WM_VISTA: u32 = WM_APP + 1;
pub const WM_ABRIR_PANEL: u32 = WM_APP + 2;
const WM_LOGIN_FIN: u32 = WM_APP + 3;
const WM_INI_CERRADO: u32 = WM_APP + 4;
pub const WM_ELEVEN: u32 = WM_APP + 5;
const WM_MOUSELEAVE: u32 = 0x02A3;
const T_SISTEMA: usize = 1;
const T_RELOJ: usize = 2;

// Órdenes del menú.
const M_PANEL: usize = 1;
const M_ACTUALIZAR: usize = 2;
const M_EXACTOS: usize = 3;
const M_ENCIMA: usize = 4;
const M_INICIO: usize = 5;
const M_SISTEMA: usize = 6;
const M_CUENTAS: usize = 7;
const M_SALIR: usize = 8;
const M_ELEVEN_PEGAR: usize = 9;
const M_ELEVEN_QUITAR: usize = 10;

/// Color de ElevenLabs.
const ELEVEN: u32 = 0xFFE58FB5;

#[derive(Clone, Copy)]
struct Letras {
    titulo: HFONT,
    nombre: HFONT,
    cabecera: HFONT,
    peq: HFONT,
    peq_b: HFONT,
    diminuta: HFONT,
    valor: HFONT,
    fila: HFONT,
    fila_exacta: HFONT,
    grande: HFONT,
    grande_exacta: HFONT,
    pct: HFONT,
    anillo: HFONT,
}

impl Letras {
    fn crear(dpi: u32) -> Self {
        let f = |pt: f32, semi: bool| {
            if semi { crear_fuente("Segoe UI Semibold", pt, 600, dpi) } else { crear_fuente("Segoe UI", pt, 400, dpi) }
        };
        Self {
            titulo: f(10.0, true),
            nombre: f(9.5, true),
            cabecera: f(8.5, true),
            peq: f(7.5, false),
            peq_b: f(7.5, true),
            diminuta: f(6.75, false),
            valor: f(9.0, false),
            fila: f(13.0, true),
            fila_exacta: f(10.0, true),
            grande: f(17.0, true),
            grande_exacta: f(12.5, true),
            pct: f(11.0, true),
            anillo: f(7.5, true),
        }
    }
    fn borrar(&self) {
        for f in [
            self.titulo, self.nombre, self.cabecera, self.peq, self.peq_b, self.diminuta, self.valor, self.fila, self.fila_exacta,
            self.grande, self.grande_exacta, self.pct, self.anillo,
        ] {
            // SAFETY: letras creadas por `crear` que ya no se usan.
            unsafe { DeleteObject(f as _) };
        }
    }
}

#[derive(Clone)]
enum Zona {
    Sistema,
    Cuenta(String),
    Grupo,
    GrupoEleven,
    Eleven,
}

struct Elem {
    r: Rect,
    zona: Zona,
    idx: (usize, usize),
}

/// Botón pulsable: «+ cuenta» (correo vacío) o «Iniciar sesión».
struct Boton {
    r: Rect,
    tipo: Tipo,
    correo: Option<String>,
}

pub struct Widget {
    pub hwnd: HWND,
    dpi: u32,
    letras: Letras,
    app: Rc<App>,
    pub vista: Option<Vista>,
    eleven: Option<crate::eleven::Estado>,
    expandida: Option<String>,
    sobre: Option<String>,
    sobre_sistema: bool,
    botones: Vec<Boton>,
    nota: Option<(String, Instant)>,
    arrastre: Option<(POINT, RECT)>,
    movido: bool,
    hist_ram: VecDeque<f32>,
    hist_cpu: VecDeque<f32>,
    hist_gpu: VecDeque<f32>,
    login_ocupado: bool,
    ultimo_ag: Option<Instant>,
    captura: bool,
}

thread_local! {
    static W_: RefCell<Option<Widget>> = const { RefCell::new(None) };
}

/// Lo que hay que hacer tras soltar el estado (las llamadas que reenvían mensajes van fuera del préstamo).
enum Accion {
    Nada,
    Mover(i32, i32),
    Redimensionar,
    Menu(i32, i32),
    Panel,
    Login(Tipo, Option<String>),
}

fn con<R>(f: impl FnOnce(&mut Widget) -> R) -> Option<R> {
    W_.with(|w| w.try_borrow_mut().ok().and_then(|mut w| w.as_mut().map(f)))
}

impl Widget {
    pub fn nuevo(hwnd: HWND, dpi: u32, app: Rc<App>, captura: bool) -> Self {
        Self {
            hwnd,
            dpi,
            letras: Letras::crear(dpi),
            app,
            vista: None,
            eleven: None,
            expandida: None,
            sobre: None,
            sobre_sistema: false,
            botones: Vec::new(),
            nota: None,
            arrastre: None,
            movido: false,
            hist_ram: VecDeque::with_capacity(HIST),
            hist_cpu: VecDeque::with_capacity(HIST),
            hist_gpu: VecDeque::with_capacity(HIST),
            login_ocupado: false,
            ultimo_ag: None,
            captura,
        }
    }

    fn s(&self, v: i32) -> i32 {
        esc(v, self.dpi)
    }

    fn mostrar_sistema(&self) -> bool {
        self.app.cfg.lock().map(|c| c.mostrar_sistema).unwrap_or(true)
    }

    fn exacto(&self) -> bool {
        self.app.cfg.lock().map(|c| c.exacto).unwrap_or(false)
    }

    /// Posición de cada bloque, en medidas a 100 %, y alto total.
    fn distribuir(&self) -> (Vec<Elem>, i32) {
        let mut v = Vec::new();
        let mut y = HEADER;
        if self.mostrar_sistema() {
            v.push(Elem { r: Rect::new(PAD, y, W - 2 * PAD, SYS_H), zona: Zona::Sistema, idx: (0, 0) });
            y += SYS_H + GAP + 6;
        }
        let mut hay = false;
        if let Some(vista) = &self.vista {
            for (gi, g) in vista.grupos.iter().enumerate() {
                hay = true;
                v.push(Elem { r: Rect::new(PAD, y, W - 2 * PAD, GROUP_H), zona: Zona::Grupo, idx: (gi, 0) });
                y += GROUP_H;
                for (ai, a) in g.filas.iter().enumerate() {
                    let h = if self.expandida.as_deref() == Some(&a.clave) { CARD_H } else { ROW_H };
                    v.push(Elem { r: Rect::new(PAD, y, W - 2 * PAD, h), zona: Zona::Cuenta(a.clave.clone()), idx: (gi, ai) });
                    y += h + GAP;
                }
                y += 4;
            }
        }
        if !hay {
            y += 40;
        }
        if self.eleven.is_some() {
            v.push(Elem { r: Rect::new(PAD, y, W - 2 * PAD, GROUP_H), zona: Zona::GrupoEleven, idx: (0, 0) });
            y += GROUP_H;
            v.push(Elem { r: Rect::new(PAD, y, W - 2 * PAD, ROW_H), zona: Zona::Eleven, idx: (0, 0) });
            y += ROW_H + GAP + 4;
        }
        (v, y + PAD - GAP)
    }

    pub fn alto(&self) -> i32 {
        self.distribuir().1
    }

    /// Medidas reales de la ventana (a la escala de la pantalla).
    pub fn tam(&self) -> (i32, i32) {
        (self.s(W), self.s(self.alto()))
    }

    fn elem_en(&self, x: i32, y: i32) -> Option<Elem> {
        let (x, y) = ((x as f32 * 96.0 / self.dpi as f32) as i32, (y as f32 * 96.0 / self.dpi as f32) as i32);
        self.distribuir().0.into_iter().find(|e| !matches!(e.zona, Zona::Grupo | Zona::GrupoEleven) && e.r.contiene(x, y))
    }

    pub fn tomar_muestra(&mut self) {
        let r = {
            let mon = self.app.mon.borrow();
            mon.resumen()
        };
        let push = |h: &mut VecDeque<f32>, v: f32| {
            if h.len() == HIST {
                h.pop_front();
            }
            h.push_back(v);
        };
        let ram = if r.ram_total > 0 { 100.0 * r.ram_usada as f32 / r.ram_total as f32 } else { 0.0 };
        push(&mut self.hist_ram, ram);
        push(&mut self.hist_cpu, r.cpu_pct);
        let gpu = gpu_principal(&r).map(|g| if g.ded_total > 0 { 100.0 * g.ded_usada as f32 / g.ded_total as f32 } else { 0.0 });
        push(&mut self.hist_gpu, gpu.unwrap_or(0.0));
    }

    pub fn nota(&mut self, t: &str, segundos: u64) {
        self.nota = Some((t.to_string(), Instant::now() + Duration::from_secs(segundos)));
    }

    // ------------------------------------------------------------ dibujo

    pub fn pintar(&mut self, l: &mut Lienzo) {
        let k = self.dpi;
        let s = move |v: i32| esc(v, k);
        let (ancho, alto) = (l.ancho, l.alto);
        l.limpiar(BG);
        l.borde_redondo(Rect::new(0, 0, ancho, alto), s(14) as f32, EDGE, 1.0);

        self.botones.clear();
        let f = self.letras;
        txt(l, "PURGA", f.cabecera, MUTED, s(PAD + 4), s(11));
        let mut estado = match (&self.vista, self.app.fondo.progreso()) {
            (_, Some(p)) => format!("Leyendo {p}"),
            (None, None) => "Leyendo registros…".to_string(),
            (Some(v), None) => format!("hoy {}  ·  {}", num_corto(v.hoy, self.exacto()), v.hora),
        };
        if let Some((t, hasta)) = &self.nota {
            if Instant::now() < *hasta {
                estado = t.clone();
            }
        }
        der(l, &estado, f.peq, MUTED, s(W - PAD - 6), s(13));

        let (elems, _) = self.distribuir();
        let vista = self.vista.clone();
        let eleven = self.eleven.clone();
        if vista.as_ref().map_or(true, |v| v.grupos.is_empty()) {
            let y = elems.iter().filter(|e| matches!(e.zona, Zona::Sistema)).last().map_or(HEADER, |e| e.r.abajo() + GAP);
            let t = if vista.is_none() { "Contando tokens…" } else { "No se encontraron registros de Claude Code, Codex ni Antigravity." };
            txt(l, t, self.letras.peq, MUTED, s(PAD + 4), s(y + 10));
        }
        for e in &elems {
            let r = Rect::new(s(e.r.x), s(e.r.y), s(e.r.w), s(e.r.h));
            match &e.zona {
                Zona::Sistema => self.pintar_sistema(l, r),
                Zona::GrupoEleven => {
                    if let Some(e) = &eleven {
                        self.pintar_grupo_eleven(l, e, r)
                    }
                }
                Zona::Eleven => {
                    if let Some(e) = &eleven {
                        self.pintar_eleven(l, e, r)
                    }
                }
                Zona::Grupo => {
                    if let Some(v) = &vista {
                        self.pintar_grupo(l, &v.grupos[e.idx.0], r)
                    }
                }
                Zona::Cuenta(clave) => {
                    if let Some(v) = &vista {
                        let a = &v.grupos[e.idx.0].filas[e.idx.1];
                        if self.expandida.as_deref() == Some(clave.as_str()) {
                            self.pintar_ficha(l, a, r)
                        } else {
                            self.pintar_fila(l, a, r)
                        }
                    }
                }
            }
        }
    }

    fn pintar_sistema(&mut self, l: &mut Lienzo, r: Rect) {
        let k = self.dpi;
        let s = move |v: i32| esc(v, k);
        l.redondo(r, s(9) as f32, if self.sobre_sistema { CARD_HOVER } else { CARD });
        let res = self.app.mon.borrow().resumen();
        let f = self.letras;
        let col = (r.w - s(8)) / 3;
        let ram_pct = if res.ram_total > 0 { 100.0 * res.ram_usada as f64 / res.ram_total as f64 } else { 0.0 };
        let gpu = gpu_principal(&res);
        let datos: [(&str, f64, String, String, u32, &VecDeque<f32>); 3] = [
            ("RAM", ram_pct, dibujo::gb(res.ram_usada), format!("de {}", dibujo::gb(res.ram_total)), dibujo::tema::RAM, &self.hist_ram),
            match gpu {
                Some(g) => (
                    "GRÁFICA",
                    if g.ded_total > 0 { 100.0 * g.ded_usada as f64 / g.ded_total as f64 } else { 0.0 },
                    dibujo::gb(g.ded_usada),
                    format!("de {}", dibujo::gb(g.ded_total)),
                    dibujo::tema::GPU,
                    &self.hist_gpu,
                ),
                None => ("GRÁFICA", 0.0, "–".into(), "sin datos".into(), dibujo::tema::GPU, &self.hist_gpu),
            },
            ("CPU", res.cpu_pct as f64, dibujo::miles(res.num_procesos as i64), "procesos".into(), dibujo::tema::CPU, &self.hist_cpu),
        ];
        let ring = s(38);
        for (i, (etq, p, v1, v2, c, hist)) in datos.iter().enumerate() {
            let x = r.x + s(6) + col * i as i32;
            let y = r.y + s(8);
            // Historial: línea fina bajo el texto de la columna.
            let tx = x + ring + s(7);
            let tw = col - ring - s(9);
            let hr = Rect::new(tx, r.abajo() - s(13), tw - s(4), s(8));
            if hist.len() > 1 {
                let paso = hr.w as f32 / (HIST - 1) as f32;
                let x0 = hr.derecha() as f32 - paso * (hist.len() - 1) as f32;
                let pts: Vec<(f32, f32)> = hist
                    .iter()
                    .enumerate()
                    .map(|(k, v)| (x0 + paso * k as f32, hr.abajo() as f32 - hr.h as f32 * (v.clamp(0.0, 100.0) / 100.0)))
                    .collect();
                l.area(&pts, hr.abajo() as f32, alfa(*c, 18));
                l.polilinea(&pts, self.s(1) as f32 * 1.2, alfa(*c, 150));
            }
            gauge(l, x as f32, y as f32, ring as f32, *p, *c, true, self.s(4) as f32);
            centro(l, &pct(*p), f.anillo, TEXT, x + ring / 2, y + ring / 2 - s(7));
            txt_w(l, etq, f.peq_b, *c, tx, y + s(1), tw);
            txt_w(l, v1, f.nombre, TEXT, tx, y + s(13), tw);
            txt_w(l, v2, f.diminuta, FAINT, tx, y + s(29), tw);
        }
    }

    fn pintar_grupo(&mut self, l: &mut Lienzo, g: &Grupo, r: Rect) {
        let k = self.dpi;
        let s = move |v: i32| esc(v, k);
        let f = self.letras;
        let ac = acento(g.tipo);
        txt(l, &g.nombre.to_uppercase(), f.peq_b, ac, r.x + s(4), r.y + s(3));
        let mut fin = r.derecha() - s(4);
        if !self.captura {
            let add = "+ cuenta";
            let an = l.medir(add, f.peq_b);
            let b = Rect::new(r.derecha() - an - s(4), r.y + s(1), an + s(4), s(16));
            txt(l, add, f.peq_b, alfa(ac, 200), b.x + s(2), r.y + s(3));
            self.botones.push(Boton { r: b, tipo: g.tipo, correo: None });
            fin = b.x - s(8);
        }
        if g.filas.len() > 1 {
            der(l, &format!("hoy {}", num_corto(g.hoy, self.exacto())), f.peq, FAINT, fin, r.y + s(3));
        }
    }

    fn pintar_fila(&mut self, l: &mut Lienzo, a: &Cuenta, r: Rect) {
        let k = self.dpi;
        let s = move |v: i32| esc(v, k);
        let ac = acento(a.tipo);
        let exacto = self.exacto();
        l.redondo(r, s(9) as f32, CARD);
        l.redondo(Rect::new(r.x + s(5), r.y + s(12), s(3), r.h - s(24)), s(2) as f32, if a.sin_asignar { alfa(ac, 90) } else { ac });

        let f = self.letras;
        let nombre_w = s(132);
        txt_w(l, &a.nombre, f.nombre, if a.sin_asignar { MUTED } else { TEXT }, r.x + s(14), r.y + s(9), nombre_w);
        let ahora = ahora_unix();
        let mut sub = if a.sin_asignar { "historial anterior".to_string() } else { modelo_corto(&a.modelo) };
        let visto = visto_corto(a.ultimo, ahora);
        if !visto.is_empty() {
            sub = if sub.is_empty() { visto } else { format!("{sub} · {visto}") };
        }
        if a.activa {
            sub = if sub.is_empty() { "● activa".into() } else { format!("● activa · {sub}") };
        }
        if !self.captura && !a.activa && !a.sin_asignar && self.sobre.as_deref() == Some(a.clave.as_str()) {
            self.boton_login(l, a, Rect::new(r.x + s(13), r.y + s(29), s(96), s(18)));
        } else {
            txt_w(l, &sub, self.letras.peq, if a.activa { ac } else { MUTED }, r.x + s(15), r.y + s(32), nombre_w);
        }

        let (rs, ry) = (s(34), r.y + s(4));
        if plan_real(a) {
            self.mini_limite(l, a.primario.as_ref(), r.x + s(150), ry, rs, "5 h", ac, ahora);
            self.mini_limite(l, a.secundario.as_ref(), r.x + s(192), ry, rs, "sem.", ac, ahora);
        } else {
            self.mini_anillo(l, pct_5h(a), r.x + s(150), ry, rs, "5 h", ac, a.limite_5h > 0);
            self.mini_anillo(l, pct_semana(a), r.x + s(192), ry, rs, "sem.", ac, a.limite_semana > 0);
        }
        let f = self.letras;
        let vf = if exacto { f.fila_exacta } else { f.fila };
        let total = a.hoy.total();
        let cifra = num(total, exacto);
        let ny = r.y + s(if exacto { 10 } else { 7 });
        der(l, &cifra, vf, if total > 0 { TEXT } else { FAINT }, r.derecha() - s(10), ny);
        // «hoy» junto a la cifra: se reinicia a medianoche.
        let ancho = l.medir(&cifra, vf);
        der(l, "hoy", f.peq, FAINT, r.derecha() - s(10) - ancho - s(4), ny + s(if exacto { 3 } else { 6 }));
        der(l, &format!("7 d  {}", num_corto(a.d7, exacto)), f.peq, MUTED, r.derecha() - s(10), r.y + s(33));
    }

    fn pintar_grupo_eleven(&mut self, l: &mut Lienzo, e: &crate::eleven::Estado, r: Rect) {
        let k = self.dpi;
        let s = move |v: i32| esc(v, k);
        let f = self.letras;
        txt(l, "ELEVENLABS", f.peq_b, ELEVEN, r.x + s(4), r.y + s(3));
        if e.leido > 0 {
            der(l, &format!("leído {}", visto_corto(e.leido, ahora_unix())), f.peq, FAINT, r.derecha() - s(4), r.y + s(3));
        }
    }

    /// Fila de ElevenLabs: créditos del periodo (no tokens), con el % usado y el reinicio.
    fn pintar_eleven(&mut self, l: &mut Lienzo, e: &crate::eleven::Estado, r: Rect) {
        let k = self.dpi;
        let s = move |v: i32| esc(v, k);
        let f = self.letras;
        let exacto = self.exacto();
        let ahora = ahora_unix();
        l.redondo(r, s(9) as f32, CARD);
        l.redondo(Rect::new(r.x + s(5), r.y + s(12), s(3), r.h - s(24)), s(2) as f32, ELEVEN);
        let nombre_w = s(132);
        let nombre = match &e.datos {
            Some(d) if !d.plan.is_empty() => format!("ElevenLabs {}", plan(&d.plan)),
            _ => "ElevenLabs".to_string(),
        };
        txt_w(l, &nombre, f.nombre, TEXT, r.x + s(14), r.y + s(9), nombre_w);
        let (sub, color) = match (&e.error, &e.datos) {
            (Some(err), _) => (err.clone(), DANGER),
            (None, Some(d)) if d.reinicio > ahora => (format!("créditos · reinicia en {}", compacto(d.reinicio - ahora)), MUTED),
            (None, Some(_)) => ("créditos".to_string(), MUTED),
            (None, None) => ("consultando…".to_string(), MUTED),
        };
        txt_w(l, &sub, f.peq, color, r.x + s(15), r.y + s(32), nombre_w);
        let Some(d) = &e.datos else { return };
        let (rs, ry) = (s(34), r.y + s(4));
        self.mini_anillo(l, d.pct(), r.x + s(150), ry, rs, &d.periodo, ELEVEN, true);
        let vf = if exacto { f.fila_exacta } else { f.fila };
        let cifra = num(d.usados, exacto);
        let ny = r.y + s(if exacto { 10 } else { 7 });
        der(l, &cifra, vf, if d.usados > 0 { TEXT } else { FAINT }, r.derecha() - s(10), ny);
        let ancho = l.medir(&cifra, vf);
        der(l, "usados", f.peq, FAINT, r.derecha() - s(10) - ancho - s(4), ny + s(if exacto { 3 } else { 6 }));
        der(l, &format!("de {}", num_corto(d.limite, exacto)), f.peq, MUTED, r.derecha() - s(10), r.y + s(33));
    }

    fn boton_login(&mut self, l: &mut Lienzo, a: &Cuenta, b: Rect) {
        let ac = acento(a.tipo);
        l.redondo(b, self.s(9) as f32, alfa(ac, 40));
        l.borde_redondo(b, self.s(9) as f32, alfa(ac, 160), 1.0);
        centro(l, "Iniciar sesión", self.letras.peq_b, TEXT, b.x + b.w / 2, b.y + self.s(3));
        self.botones.push(Boton { r: b, tipo: a.tipo, correo: Some(a.correo.clone()) });
    }

    #[allow(clippy::too_many_arguments)]
    fn mini_anillo(&self, l: &mut Lienzo, p: f64, x: i32, y: i32, tam: i32, etq: &str, ac: u32, aviso: bool) {
        gauge(l, x as f32, y as f32, tam as f32, p, ac, aviso, self.s(4) as f32 * 0.9);
        centro(l, &pct(p), self.letras.anillo, TEXT, x + tam / 2, y + tam / 2 - self.s(6));
        centro(l, etq, self.letras.diminuta, FAINT, x + tam / 2, y + tam + self.s(2));
    }

    #[allow(clippy::too_many_arguments)]
    fn mini_limite(&self, l: &mut Lienzo, lim: Option<&Limite>, x: i32, y: i32, tam: i32, etq: &str, ac: u32, ahora: i64) {
        let (p, t) = match lim {
            Some(li) => {
                let p = if li.reinicia > 0 && li.reinicia <= ahora { 0.0 } else { li.pct };
                (p, pct(p))
            }
            None => (0.0, "–".to_string()),
        };
        gauge(l, x as f32, y as f32, tam as f32, p, ac, true, self.s(4) as f32 * 0.9);
        centro(l, &t, self.letras.anillo, TEXT, x + tam / 2, y + tam / 2 - self.s(6));
        centro(l, etq, self.letras.diminuta, FAINT, x + tam / 2, y + tam + self.s(2));
    }

    fn pintar_ficha(&mut self, l: &mut Lienzo, a: &Cuenta, r: Rect) {
        let k = self.dpi;
        let s = move |v: i32| esc(v, k);
        let ac = acento(a.tipo);
        let exacto = self.exacto();
        l.redondo(r, s(10) as f32, CARD_HOVER);
        l.circulo((r.x + s(18)) as f32, (r.y + s(19)) as f32, s(4) as f32, ac);
        txt_w(l, &a.nombre, self.letras.titulo, TEXT, r.x + s(27), r.y + s(10), s(170));
        let mut sub = modelo_corto(&a.modelo);
        if a.tipo == Tipo::Codex && !a.plan.is_empty() {
            sub = if sub.is_empty() { plan(&a.plan) } else { format!("{} · {sub}", plan(&a.plan)) };
        }
        if a.activa {
            let t = if sub.is_empty() { "● activa".into() } else { format!("● activa · {sub}") };
            der(l, &t, self.letras.peq, ac, r.derecha() - s(12), r.y + s(13));
        } else if !self.captura && !a.sin_asignar {
            self.boton_login(l, a, Rect::new(r.derecha() - s(108), r.y + s(9), s(96), s(18)));
        } else {
            der(l, &sub, self.letras.peq, MUTED, r.derecha() - s(12), r.y + s(13));
        }

        let f = self.letras;
        let (gy, gs) = (r.y + s(38), s(64));
        let (g1, g2) = (r.x + s(12), r.x + s(12) + gs + s(10));
        let ahora = ahora_unix();
        if plan_real(a) {
            self.limite(l, a.primario.as_ref(), g1, gy, gs, "5 h", ac, ahora);
            self.limite(l, a.secundario.as_ref(), g2, gy, gs, "semana", ac, ahora);
            if a.tipo == Tipo::Claude {
                txt_w(l, "% real del plan (barra de estado)", f.diminuta, FAINT, g1 + s(2), gy + gs + s(18), s(150));
            }
        } else {
            let (p5, pw) = (pct_5h(a), pct_semana(a));
            gauge(l, g1 as f32, gy as f32, gs as f32, p5, ac, a.limite_5h > 0, s(6) as f32);
            centro(l, &pct(p5), f.pct, TEXT, g1 + gs / 2, gy + gs / 2 - s(9));
            centro(l, "5 h", f.peq, MUTED, g1 + gs / 2, gy + gs - s(13));
            let fin = if a.fin_bloque > ahora { format!("en {}", compacto(a.fin_bloque - ahora)) } else { "sin ventana".into() };
            centro(l, &fin, f.peq, MUTED, g1 + gs / 2, gy + gs + s(3));

            gauge(l, g2 as f32, gy as f32, gs as f32, pw, ac, a.limite_semana > 0, s(6) as f32);
            centro(l, &pct(pw), f.pct, TEXT, g2 + gs / 2, gy + gs / 2 - s(9));
            centro(l, "semana", f.peq, MUTED, g2 + gs / 2, gy + gs - s(13));
            centro(l, "7 días", f.peq, MUTED, g2 + gs / 2, gy + gs + s(3));

            let base = if a.limite_5h > 0 || a.limite_semana > 0 { "% de tu límite" } else { "% de tu récord" };
            txt_w(l, &format!("{base} · ventana 5 h: {}", num_corto(a.bloque, exacto)), f.diminuta, FAINT, g1 + s(2), gy + gs + s(18), s(150));
        }

        let (sx, sr) = (r.x + s(166), r.derecha() - s(12));
        txt(l, "HOY", f.peq_b, MUTED, sx, gy - s(5));
        let big = if exacto { f.grande_exacta } else { f.grande };
        txt_w(l, &num(a.hoy.total(), exacto), big, TEXT, sx - s(1), gy + s(if exacto { 9 } else { 5 }), sr - sx + s(2));
        let ly = gy + s(34);
        let fila = |l: &mut Lienzo, etq: &str, v: &str, y: i32| {
            txt(l, etq, f.peq, MUTED, sx, y + s(2));
            der(l, v, f.valor, TEXT, sr, y);
        };
        fila(l, "7 días", &num(a.d7, exacto), ly);
        fila(l, "30 días", &num(a.d30, exacto), ly + s(15));
        // Siempre abreviado: dos cifras exactas no caben junto a la etiqueta.
        fila(l, "ent. / salida", &format!("{} / {}", num_corto(a.hoy.entrada, false), num_corto(a.hoy.salida, false)), ly + s(30));
        let ent = a.hoy.entrada + a.hoy.cache_leida + a.hoy.cache_escrita;
        let mut cache = num_corto(a.hoy.cache_leida, exacto);
        if ent > 0 {
            cache = format!("{cache} · {}", pct(100.0 * a.hoy.cache_leida as f64 / ent as f64));
        }
        fila(l, "caché", &cache, ly + s(45));

        let (by, bh, bx, bw) = (r.abajo() - s(40), s(18) as f32, r.x + s(14), r.w - s(28));
        let max = a.chispa.iter().copied().max().unwrap_or(0).max(1);
        let slot = bw as f32 / 14.0;
        for (i, &v) in a.chispa.iter().enumerate() {
            let hh = if v == 0 { 2.0 } else { (bh * v as f32 / max as f32).max(2.0) };
            let c = if i == 13 { ac } else { alfa(ac, if v == 0 { 50 } else { 110 }) };
            let x = bx as f32 + i as f32 * slot + 2.0;
            let rr = Rect::new(x.round() as i32, (by as f32 + bh - hh).round() as i32, (slot - 4.0).round() as i32, hh.round() as i32);
            l.redondo(rr, s(2) as f32, c);
        }
        txt(l, "últimos 14 días", f.peq, FAINT, bx - 1, r.abajo() - s(18));
        der(l, &visto(a.ultimo, ahora), f.peq, FAINT, r.derecha() - s(12), r.abajo() - s(18));
    }

    #[allow(clippy::too_many_arguments)]
    fn limite(&self, l: &mut Lienzo, lim: Option<&Limite>, x: i32, y: i32, tam: i32, etq: &str, ac: u32, ahora: i64) {
        let (p, sub) = match lim {
            None => (0.0, "sin datos".to_string()),
            Some(li) if li.reinicia > 0 && li.reinicia <= ahora => (0.0, "reiniciado".into()),
            Some(li) => (li.pct, if li.reinicia > 0 { format!("en {}", compacto(li.reinicia - ahora)) } else { String::new() }),
        };
        let f = self.letras;
        gauge(l, x as f32, y as f32, tam as f32, p, ac, true, self.s(6) as f32);
        centro(l, &pct(p), f.pct, TEXT, x + tam / 2, y + tam / 2 - self.s(9));
        centro(l, etq, f.peq, MUTED, x + tam / 2, y + tam - self.s(13));
        centro(l, &sub, f.peq, MUTED, x + tam / 2, y + tam + self.s(3));
    }
}

/// Medida a 100 % llevada a la escala de la pantalla.
fn esc(v: i32, dpi: u32) -> i32 {
    (v as f32 * dpi as f32 / 96.0).round() as i32
}

fn gpu_principal(r: &sistema::Resumen) -> Option<&sistema::GpuResumen> {
    r.gpus.iter().max_by_key(|g| g.ded_total)
}

/// Medidor de 270° como los de Tokenmeter.
fn gauge(l: &mut Lienzo, x: f32, y: f32, tam: f32, p: f64, ac: u32, avisos: bool, grosor: f32) {
    let ins = grosor / 2.0 + 1.0;
    let (cx, cy, rad) = (x + tam / 2.0, y + tam / 2.0, tam / 2.0 - ins);
    l.arco(cx, cy, rad, 135.0, 270.0, grosor, TRACK);
    let v = p.clamp(0.0, 100.0);
    if v <= 0.0 {
        return;
    }
    let c = if avisos && p >= 90.0 {
        DANGER
    } else if avisos && p >= 75.0 {
        WARN
    } else {
        ac
    };
    l.arco(cx, cy, rad, 135.0, (270.0 * v / 100.0).max(1.5) as f32, grosor, c);
}

/// Si la cuenta trae límites reales del plan (Codex siempre; Claude si la barra de estado los guardó).
fn plan_real(a: &Cuenta) -> bool {
    !a.sin_asignar && (a.tipo == Tipo::Codex || a.primario.is_some() || a.secundario.is_some())
}

fn txt(l: &mut Lienzo, s: &str, f: HFONT, c: u32, x: i32, y: i32) {
    l.texto(s, f, Rect::new(x, y, 4000, 200), c, Alin::IZQ);
}
fn txt_w(l: &mut Lienzo, s: &str, f: HFONT, c: u32, x: i32, y: i32, w: i32) {
    l.texto(s, f, Rect::new(x, y, w, 200), c, Alin::IZQ);
}
fn der(l: &mut Lienzo, s: &str, f: HFONT, c: u32, derecha: i32, y: i32) {
    l.texto(s, f, Rect::new(derecha - 4000, y, 4000, 200), c, Alin::DER);
}
fn centro(l: &mut Lienzo, s: &str, f: HFONT, c: u32, cx: i32, y: i32) {
    l.texto(s, f, Rect::new(cx - 2000, y, 4000, 200), c, Alin::CENTRO);
}

// ------------------------------------------------------------------ ventana

pub fn registrar_clase() {
    let clase = dibujo::w(CLASE);
    // SAFETY: estructura local completa; la clase vive todo el proceso.
    unsafe {
        let hinst = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null_mut());
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc_ventana),
            hInstance: hinst,
            hIcon: LoadIconW(hinst, 1 as _),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: clase.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassExW(&wc);
    }
}

/// Crea el widget, lo coloca donde se dejó y lo muestra.
pub fn crear(app: Rc<App>) -> HWND {
    let (x, y, encima, opacidad) = {
        let c = app.cfg.lock().expect("config");
        (c.x, c.y, c.encima, c.opacidad)
    };
    let clase = dibujo::w(CLASE);
    let titulo = dibujo::w("Purga");
    let mut ex = WS_EX_TOOLWINDOW | WS_EX_LAYERED;
    if encima {
        ex |= WS_EX_TOPMOST;
    }
    // SAFETY: clase registrada; cadenas terminadas en cero.
    let h = unsafe {
        CreateWindowExW(ex, clase.as_ptr(), titulo.as_ptr(), WS_POPUP, 0, 0, 10, 10, null_mut(), null_mut(), null_mut(), null_mut())
    };
    let dpi = dibujo::dpi_de(h);
    dibujo::estilo_ventana(h, true);
    // SAFETY: ventana recién creada.
    unsafe { SetLayeredWindowAttributes(h, 0, (opacidad.clamp(0.3, 1.0) * 255.0) as u8, LWA_ALPHA) };
    let mut w = Widget::nuevo(h, dpi, app, false);
    w.tomar_muestra();
    let (an, al) = w.tam();
    W_.with(|c| *c.borrow_mut() = Some(w));
    let (px, py) = colocar(x, y, an, al);
    // SAFETY: ventana propia.
    unsafe {
        SetWindowPos(h, null_mut(), px, py, an, al, SWP_NOZORDER | SWP_NOACTIVATE);
        ShowWindow(h, SW_SHOWNOACTIVATE);
    }
    h
}

/// Posición guardada si cae en alguna pantalla; si no, arriba a la derecha de la principal.
fn colocar(x: i32, y: i32, an: i32, al: i32) -> (i32, i32) {
    if x != i32::MIN && y != i32::MIN {
        let r = RECT { left: x, top: y, right: x + an.min(60), bottom: y + al.min(40) };
        // SAFETY: rectángulo local.
        let m = unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONULL) };
        if !m.is_null() {
            return (x, y);
        }
    }
    let mut wa = RECT { left: 0, top: 0, right: 1280, bottom: 720 };
    // SAFETY: estructura local del tamaño pedido.
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut wa as *mut RECT).cast(), 0) };
    (wa.right - an - 24, wa.top + 24)
}

/// Llamado por el hilo de fondo (vía WM_VISTA) o al cambiar opciones.
pub fn recolocar() {
    let r = con(|w| {
        let (an, al) = w.tam();
        (w.hwnd, an, al)
    });
    if let Some((h, an, al)) = r {
        // SAFETY: ventana propia; SetWindowPos vuelve a entrar en proc_ventana, por eso va fuera del préstamo.
        unsafe {
            SetWindowPos(h, null_mut(), 0, 0, an, al, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
            InvalidateRect(h, null_mut(), 0);
        }
    }
}

fn punto(lp: LPARAM) -> (i32, i32) {
    ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32)
}

fn cursor() -> POINT {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: estructura local.
    unsafe { GetCursorPos(&mut p) };
    p
}

unsafe extern "system" fn proc_ventana(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(h, &mut ps);
            let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetClientRect(h, &mut rc);
            let pintado = con(|w| {
                let mut l = Lienzo::nuevo(hdc, rc.right, rc.bottom, w.dpi);
                w.pintar(&mut l);
                l.volcar(hdc);
            });
            if pintado.is_none() {
                FillRect(hdc, &rc, GetStockObject(BLACK_BRUSH) as _);
            }
            EndPaint(h, &ps);
            return 0;
        }
        WM_LBUTTONDOWN => {
            SetCapture(h);
            let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetWindowRect(h, &mut r);
            let c = cursor();
            con(|w| {
                w.arrastre = Some((c, r));
                w.movido = false;
            });
            return 0;
        }
        WM_MOUSEMOVE => {
            let (x, y) = punto(lp);
            let c = cursor();
            let acc = con(|w| {
                if let Some((p0, r0)) = w.arrastre {
                    if !w.movido && (c.x - p0.x).abs() + (c.y - p0.y).abs() < 4 {
                        return Accion::Nada;
                    }
                    w.movido = true;
                    return Accion::Mover(r0.left + c.x - p0.x, r0.top + c.y - p0.y);
                }
                let e = w.elem_en(x, y);
                let sobre = match &e {
                    Some(Elem { zona: Zona::Cuenta(k), .. }) => Some(k.clone()),
                    _ => None,
                };
                let sis = matches!(e, Some(Elem { zona: Zona::Sistema, .. }));
                let en_boton = w.botones.iter().any(|b| b.r.contiene(x, y));
                SetCursor(LoadCursorW(null_mut(), if en_boton || sis { IDC_HAND } else { IDC_ARROW }));
                if sobre != w.sobre || sis != w.sobre_sistema {
                    w.sobre = sobre;
                    w.sobre_sistema = sis;
                    InvalidateRect(h, null_mut(), 0);
                }
                let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                TrackMouseEvent(&mut tme);
                Accion::Nada
            });
            if let Some(Accion::Mover(nx, ny)) = acc {
                SetWindowPos(h, null_mut(), nx, ny, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
            return 0;
        }
        WM_MOUSELEAVE => {
            con(|w| {
                if w.sobre.is_some() || w.sobre_sistema {
                    w.sobre = None;
                    w.sobre_sistema = false;
                    InvalidateRect(h, null_mut(), 0);
                }
            });
            return 0;
        }
        WM_LBUTTONUP => {
            ReleaseCapture();
            let (x, y) = punto(lp);
            let acc = con(|w| {
                if w.arrastre.take().is_none() {
                    return Accion::Nada;
                }
                if w.movido {
                    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                    GetWindowRect(h, &mut r);
                    if let Ok(mut c) = w.app.cfg.lock() {
                        c.x = r.left;
                        c.y = r.top;
                        let _ = c.guardar();
                    }
                    return Accion::Nada;
                }
                if let Some(b) = w.botones.iter().find(|b| b.r.contiene(x, y)) {
                    return Accion::Login(b.tipo, b.correo.clone());
                }
                match w.elem_en(x, y) {
                    Some(Elem { zona: Zona::Sistema, .. }) => Accion::Panel,
                    Some(Elem { zona: Zona::Cuenta(k), .. }) => {
                        w.expandida = if w.expandida.as_deref() == Some(k.as_str()) { None } else { Some(k) };
                        Accion::Redimensionar
                    }
                    _ => Accion::Nada,
                }
            });
            match acc {
                Some(Accion::Panel) => crate::abrir_panel(),
                Some(Accion::Redimensionar) => recolocar(),
                Some(Accion::Login(t, correo)) => iniciar_sesion(h, t, correo),
                _ => {}
            }
            return 0;
        }
        WM_RBUTTONUP => {
            let c = cursor();
            if let Some(Accion::Menu(x, y)) = con(|_| Accion::Menu(c.x, c.y)) {
                menu(h, x, y);
            }
            return 0;
        }
        WM_TIMER => {
            match wp {
                T_SISTEMA => {
                    let abierto = panel::abierto();
                    con(|w| {
                        if !abierto {
                            w.app.mon.borrow_mut().refrescar();
                        }
                        w.tomar_muestra();
                        InvalidateRect(h, null_mut(), 0);
                    });
                }
                T_RELOJ => {
                    InvalidateRect(h, null_mut(), 0);
                }
                _ => {}
            }
            return 0;
        }
        WM_VISTA => {
            let nueva = con(|w| w.app.fondo.tomar_vista());
            if let Some(Some(v)) = nueva {
                con(|w| w.vista = Some(v));
                recolocar();
            }
            return 0;
        }
        WM_ABRIR_PANEL => {
            crate::abrir_panel();
            return 0;
        }
        WM_ELEVEN => {
            con(|w| w.eleven = w.app.eleven.estado());
            recolocar();
            return 0;
        }
        WM_LOGIN_FIN => {
            con(|w| {
                w.login_ocupado = false;
                w.nota(if wp == 0 { "Sesión iniciada" } else { "El inicio de sesión no terminó" }, 20);
                w.app.fondo.leer_ya();
                InvalidateRect(h, null_mut(), 0);
            });
            return 0;
        }
        WM_INI_CERRADO => {
            con(|w| {
                if let Ok(mut c) = w.app.cfg.lock() {
                    let ruta = c.ruta.clone();
                    *c = tokens::Config::cargar(&ruta);
                }
                let op = w.app.cfg.lock().map(|c| c.opacidad).unwrap_or(1.0);
                SetLayeredWindowAttributes(h, 0, (op.clamp(0.3, 1.0) * 255.0) as u8, LWA_ALPHA);
                w.app.fondo.leer_ya();
            });
            recolocar();
            return 0;
        }
        WM_DPICHANGED => {
            let dpi = (wp & 0xFFFF) as u32;
            let sug = &*(lp as *const RECT);
            con(|w| {
                w.letras.borrar();
                w.letras = Letras::crear(dpi);
                w.dpi = dpi;
            });
            SetWindowPos(h, null_mut(), sug.left, sug.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            recolocar();
            return 0;
        }
        WM_DESTROY => {
            con(|w| {
                w.app.fondo.parar();
                w.letras.borrar();
            });
            PostQuitMessage(0);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, m, wp, lp)
}

pub fn arrancar_temporizadores(h: HWND, intervalo_ms: u32) {
    // SAFETY: ventana propia.
    unsafe {
        SetTimer(h, T_SISTEMA, intervalo_ms.clamp(500, 10_000), None);
        SetTimer(h, T_RELOJ, 30_000, None);
    }
}

fn menu(h: HWND, x: i32, y: i32) {
    let (exactos, encima, sistema) = con(|w| {
        let c = w.app.cfg.lock().expect("config");
        (c.exacto, c.encima, c.mostrar_sistema)
    })
    .unwrap_or((false, false, true));
    let al_inicio = dibujo::inicio::activado("Purga");
    let hay_eleven = crate::eleven::leer_clave().is_some();
    // SAFETY: menú propio, destruido al final.
    let orden = unsafe {
        let m = CreatePopupMenu();
        let item = |id: usize, t: &str, marcado: bool| {
            let t = dibujo::w(t);
            AppendMenuW(m, MF_STRING | if marcado { MF_CHECKED } else { 0 }, id, t.as_ptr());
        };
        item(M_PANEL, "Abrir panel de procesos", false);
        item(M_ACTUALIZAR, "Actualizar tokens ahora", false);
        AppendMenuW(m, MF_SEPARATOR, 0, null_mut());
        item(M_SISTEMA, "Mostrar RAM, gráfica y CPU", sistema);
        item(M_EXACTOS, "Números exactos", exactos);
        item(M_ENCIMA, "Siempre encima", encima);
        item(M_INICIO, "Iniciar con Windows", al_inicio);
        AppendMenuW(m, MF_SEPARATOR, 0, null_mut());
        item(M_CUENTAS, "Configurar cuentas…", false);
        if hay_eleven {
            item(M_ELEVEN_PEGAR, "ElevenLabs: cambiar la clave (copiada)", false);
            item(M_ELEVEN_QUITAR, "ElevenLabs: quitar la clave", false);
        } else {
            item(M_ELEVEN_PEGAR, "Añadir ElevenLabs (copia antes la clave)", false);
        }
        AppendMenuW(m, MF_SEPARATOR, 0, null_mut());
        item(M_SALIR, "Salir", false);
        SetForegroundWindow(h);
        let o = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, 0, h, null_mut());
        DestroyMenu(m);
        o as usize
    };
    match orden {
        M_PANEL => crate::abrir_panel(),
        M_ACTUALIZAR => {
            con(|w| w.app.fondo.leer_ya());
        }
        M_SISTEMA | M_EXACTOS => {
            con(|w| {
                if let Ok(mut c) = w.app.cfg.lock() {
                    if orden == M_SISTEMA {
                        c.mostrar_sistema = !c.mostrar_sistema;
                    } else {
                        c.exacto = !c.exacto;
                    }
                    let _ = c.guardar();
                }
            });
            recolocar();
        }
        M_ENCIMA => {
            let nuevo = con(|w| {
                let mut c = w.app.cfg.lock().expect("config");
                c.encima = !c.encima;
                let _ = c.guardar();
                c.encima
            })
            .unwrap_or(false);
            // SAFETY: ventana propia.
            unsafe { SetWindowPos(h, if nuevo { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        }
        M_INICIO => dibujo::inicio::poner("Purga", !al_inicio),
        M_CUENTAS => abrir_ini(h),
        M_ELEVEN_PEGAR => eleven_pegar(h),
        M_ELEVEN_QUITAR => eleven_quitar(h),
        // SAFETY: ventana propia.
        M_SALIR => unsafe {
            DestroyWindow(h);
        },
        _ => {}
    }
}

/// Guarda como clave de ElevenLabs lo que haya en el portapapeles (si lo parece) y vacía el portapapeles.
fn eleven_pegar(h: HWND) {
    use crate::eleven;
    let texto = eleven::texto_portapapeles(h).map(|t| t.trim().to_string()).unwrap_or_default();
    let nota = if !eleven::clave_valida(&texto) {
        "Copia antes tu clave de API de ElevenLabs"
    } else if eleven::guardar_clave(&texto) {
        eleven::vaciar_portapapeles(h);
        con(|w| w.app.eleven.leer_ya());
        "ElevenLabs: clave guardada, consultando…"
    } else {
        "No se pudo guardar la clave de ElevenLabs"
    };
    con(|w| w.nota(nota, 6));
    recolocar();
}

fn eleven_quitar(h: HWND) {
    let t = dibujo::w(
        "¿Quitar la clave de ElevenLabs de este equipo?\n\nElevenLabs solo enseña la clave al crearla: para volver a añadirla tendrás que tenerla copiada o crear otra.",
    );
    let tit = dibujo::w("Purga");
    // SAFETY: cadenas terminadas en cero; ventana propia.
    let r = unsafe { MessageBoxW(h, t.as_ptr(), tit.as_ptr(), MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) };
    if r != IDYES {
        return;
    }
    let ok = crate::eleven::borrar_clave();
    con(|w| {
        w.app.eleven.leer_ya();
        w.nota(if ok { "ElevenLabs: clave quitada" } else { "No se pudo quitar la clave" }, 5);
    });
    recolocar();
}

/// Abre purga.ini en el Bloc de notas y recarga al cerrarlo.
fn abrir_ini(h: HWND) {
    let ruta = con(|w| {
        let c = w.app.cfg.lock().expect("config");
        let _ = c.guardar();
        c.ruta.clone()
    });
    let Some(ruta) = ruta else { return };
    let hw = h as isize;
    std::thread::spawn(move || {
        let bloc = std::env::var("SystemRoot").map(|r| format!("{r}\\System32\\notepad.exe")).unwrap_or_else(|_| "notepad.exe".into());
        if let Ok(mut p) = std::process::Command::new(bloc).arg(&ruta).spawn() {
            let _ = p.wait();
            // SAFETY: si la ventana ya no existe, el mensaje se pierde sin más.
            unsafe { PostMessageW(hw as HWND, WM_INI_CERRADO, 0, 0) };
        }
    });
}

fn repintar(h: HWND) {
    // SAFETY: ventana propia (o nula, que no hace nada).
    unsafe { InvalidateRect(h, null_mut(), 0) };
}

fn iniciar_sesion(h: HWND, tipo: Tipo, correo: Option<String>) {
    let ocupado = con(|w| {
        if w.login_ocupado {
            w.nota("Ya hay un inicio de sesión abierto", 8);
            repintar(h);
            return true;
        }
        if tipo == Tipo::Antigravity && w.ultimo_ag.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
            return true;
        }
        false
    })
    .unwrap_or(true);
    if ocupado {
        return;
    }
    let cfg = con(|w| w.app.cfg.clone());
    let Some(cfg) = cfg else { return };
    let r = crate::fondo::lanzar_login(&cfg, tipo, correo.as_deref());
    match r {
        Err(e) => {
            let t = dibujo::w(&e);
            let tit = dibujo::w("Purga");
            // SAFETY: textos terminados en cero.
            unsafe { MessageBoxW(h, t.as_ptr(), tit.as_ptr(), MB_OK | MB_ICONINFORMATION) };
        }
        Ok(espera) => {
            con(|w| {
                w.app.fondo.rapido(Duration::from_secs(180));
                if tipo == Tipo::Antigravity {
                    w.ultimo_ag = Some(Instant::now());
                    w.nota("Cambia de cuenta en Antigravity", 120);
                } else {
                    w.login_ocupado = true;
                    w.nota("Completa el inicio en el navegador", 180);
                }
                repintar(h);
            });
            if let Some(espera) = espera {
                let hw = h as isize;
                std::thread::spawn(move || {
                    let codigo = espera();
                    // SAFETY: si la ventana ya no existe, el mensaje se pierde sin más.
                    unsafe { PostMessageW(hw as HWND, WM_LOGIN_FIN, if codigo == 0 { 0 } else { 1 }, 0) };
                });
            }
        }
    }
}

/// Pinta un fotograma sin ventana y lo guarda (para revisar el aspecto).
pub fn captura(app: Rc<App>, vista: Option<Vista>, ruta: &str, expandir_primera: bool) -> bool {
    // SAFETY: contexto de pantalla liberado al final.
    let dc = unsafe { GetDC(null_mut()) };
    let eleven = app.eleven.estado();
    let mut w = Widget::nuevo(null_mut(), 96, app, true);
    w.eleven = eleven;
    for _ in 0..3 {
        w.tomar_muestra();
    }
    if expandir_primera {
        w.expandida = vista.as_ref().and_then(|v| v.grupos.first()).and_then(|g| g.filas.first()).map(|a| a.clave.clone());
    }
    w.vista = vista;
    let (an, al) = w.tam();
    let mut l = Lienzo::nuevo(dc, an, al, 96);
    w.pintar(&mut l);
    let ok = l.guardar_png(ruta);
    drop(l);
    // SAFETY: obtenido arriba.
    unsafe { ReleaseDC(null_mut(), dc) };
    w.letras.borrar();
    ok
}
