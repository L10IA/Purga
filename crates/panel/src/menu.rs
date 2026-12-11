//! Menú contextual oscuro propio (como el ContextMenuStrip con DarkRenderer de la versión C#).
//!
//! Es una ventana emergente que no se activa: el panel conserva el foco y le pasa las teclas
//! mientras está abierto. Captura el ratón para cerrarse al hacer clic fuera.

use std::cell::RefCell;
use std::ptr::null_mut;

use dibujo::{mezclar, tema, w, Alin, Fuentes, Lienzo, Rect};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetDC, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, ReleaseDC, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::extra;

/// Mensaje que recibe el dueño al elegir una opción (`wParam` = acción).
pub(crate) const WM_MENU_ACCION: u32 = WM_APP + 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Accion {
    Desplegar = 0,
    Finalizar,
    FinalizarArbol,
    AbrirUbicacion,
    CopiarRuta,
    CopiarPid,
    CopiarLinea,
}

impl Accion {
    pub fn de(v: usize) -> Option<Accion> {
        use Accion::*;
        [Desplegar, Finalizar, FinalizarArbol, AbrirUbicacion, CopiarRuta, CopiarPid, CopiarLinea].get(v).copied()
    }
}

pub(crate) struct Elemento {
    pub texto: String,
    pub atajo: Option<&'static str>,
    pub peligro: bool,
    pub activo: bool,
    pub accion: Option<Accion>,
}

impl Elemento {
    pub fn nuevo(texto: impl Into<String>, atajo: Option<&'static str>, peligro: bool, activo: bool, accion: Option<Accion>) -> Self {
        Elemento { texto: texto.into(), atajo, peligro, activo, accion }
    }
    pub fn separador() -> Self {
        Elemento { texto: String::new(), atajo: None, peligro: false, activo: false, accion: None }
    }
    fn es_separador(&self) -> bool {
        self.texto.is_empty()
    }
}

struct Menu {
    h: HWND,
    dueno: HWND,
    elems: Vec<Elemento>,
    f: Fuentes,
    esc: f32,
    ancho: i32,
    alto: i32,
    hover: Option<usize>,
    pulsado: bool,
    inicio: (i32, i32),
    movido: bool,
}

thread_local! {
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
}

const CLASE: &str = "PurgaMenu";

fn s(esc: f32, v: f32) -> i32 {
    (v * esc).round() as i32
}

fn alto_elem(esc: f32, e: &Elemento) -> i32 {
    if e.es_separador() {
        s(esc, 9.0)
    } else {
        s(esc, 32.0)
    }
}

impl Menu {
    fn tops(&self) -> Vec<(i32, i32)> {
        let mut y = s(self.esc, 4.0);
        self.elems
            .iter()
            .map(|e| {
                let h = alto_elem(self.esc, e);
                let r = (y, h);
                y += h;
                r
            })
            .collect()
    }

    fn elem_en(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || x >= self.ancho {
            return None;
        }
        self.tops().iter().position(|&(t, h)| y >= t && y < t + h).filter(|&i| !self.elems[i].es_separador())
    }

    fn pintar(&self, l: &mut Lienzo) {
        let e = self.esc;
        l.limpiar(tema::SUPERFICIE2);
        l.borde_redondo(Rect::new(0, 0, self.ancho, self.alto), s(e, 8.0) as f32, tema::BORDE, 1.0);
        for (i, (el, (y, h))) in self.elems.iter().zip(self.tops()).enumerate() {
            if el.es_separador() {
                l.rect(Rect::new(s(e, 10.0), y + h / 2, self.ancho - s(e, 20.0), 1), tema::BORDE);
                continue;
            }
            if self.hover == Some(i) && el.activo {
                let fondo = if el.peligro { mezclar(tema::SUPERFICIE2, tema::PELIGRO, 0.22) } else { tema::BORDE };
                l.redondo(Rect::new(s(e, 4.0), y + 1, self.ancho - s(e, 8.0), h - 2), s(e, 6.0) as f32, fondo);
            }
            let c = if !el.activo {
                tema::TEXTO_DEBIL
            } else if el.peligro {
                mezclar(tema::PELIGRO, 0xFFFFFFFF, 0.25)
            } else {
                tema::TEXTO
            };
            l.texto(&el.texto, self.f.cuerpo, Rect::new(s(e, 16.0), y, self.ancho - s(e, 32.0), h), c, Alin::MEDIO);
            if let Some(a) = el.atajo {
                let ca = if el.activo { tema::TEXTO_TENUE } else { tema::TEXTO_DEBIL };
                l.texto(a, self.f.cuerpo, Rect::new(s(e, 16.0), y, self.ancho - s(e, 32.0), h), ca, Alin::DER | Alin::MEDIO);
            }
        }
    }
}

fn registrar() {
    let clase = w(CLASE);
    // SAFETY: estructura local con punteros válidos; registrar dos veces solo falla sin efectos.
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(proc_menu),
            hInstance: GetModuleHandleW(std::ptr::null()),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: clase.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassExW(&wc);
    }
}

pub(crate) fn abierto() -> bool {
    MENU.with(|m| m.try_borrow().map(|m| m.is_some()).unwrap_or(true))
}

/// Abre el menú con la esquina en (x, y) de la pantalla.
pub(crate) fn mostrar(dueno: HWND, x: i32, y: i32, elems: Vec<Elemento>, f: Fuentes, dpi: u32) {
    cerrar();
    registrar();
    let esc = dpi as f32 / 96.0;
    // Ancho: el texto más largo más su atajo.
    // SAFETY: contexto de pantalla liberado al final.
    let dc = unsafe { GetDC(null_mut()) };
    let mut ancho = s(esc, 200.0);
    for e in elems.iter().filter(|e| !e.es_separador()) {
        let mut a = s(esc, 32.0) + dibujo::medir_en(dc, &e.texto, f.cuerpo);
        if let Some(t) = e.atajo {
            a += s(esc, 40.0) + dibujo::medir_en(dc, t, f.cuerpo);
        }
        ancho = ancho.max(a);
    }
    // SAFETY: obtenido arriba.
    unsafe { ReleaseDC(null_mut(), dc) };
    let alto = s(esc, 8.0) + elems.iter().map(|e| alto_elem(esc, e)).sum::<i32>();

    // Que quepa en el monitor: si no, se abre hacia el otro lado.
    // SAFETY: estructura C de enteros; todo ceros es válido.
    let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    // SAFETY: estructura con su tamaño.
    unsafe { GetMonitorInfoW(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST), &mut mi) };
    let t = mi.rcWork;
    let mut px = if x + ancho > t.right { x - ancho } else { x };
    let mut py = if y + alto > t.bottom { y - alto } else { y };
    px = px.clamp(t.left, (t.right - ancho).max(t.left));
    py = py.clamp(t.top, (t.bottom - alto).max(t.top));

    let clase = w(CLASE);
    // SAFETY: clase registrada arriba; ventana emergente propiedad del panel.
    let h = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            clase.as_ptr(),
            clase.as_ptr(),
            WS_POPUP,
            px,
            py,
            ancho,
            alto,
            dueno,
            null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        )
    };
    if h.is_null() {
        return;
    }
    extra::esquinas_pequenas(h);
    extra::colores_marco(h, tema::SUPERFICIE2, tema::BORDE);
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: punto local.
    unsafe { GetCursorPos(&mut p) };
    MENU.with(|m| {
        *m.borrow_mut() = Some(Menu {
            h,
            dueno,
            elems,
            f,
            esc,
            ancho,
            alto,
            hover: None,
            pulsado: false,
            inicio: (p.x, p.y),
            movido: false,
        })
    });
    // SAFETY: ventana creada arriba.
    unsafe {
        ShowWindow(h, SW_SHOWNOACTIVATE);
        SetCapture(h);
    }
}

/// Cierra el menú si está abierto.
pub(crate) fn cerrar() {
    let m = MENU.with(|m| m.try_borrow_mut().ok().and_then(|mut g| g.take()));
    if let Some(m) = m {
        // SAFETY: ventana del menú; el estado ya no existe, así que sus mensajes van a DefWindowProc.
        unsafe {
            if GetCapture() == m.h {
                ReleaseCapture();
            }
            DestroyWindow(m.h);
        }
    }
}

fn elegir(i: usize) {
    let r = MENU.with(|m| {
        let g = m.borrow();
        let m = g.as_ref()?;
        let e = m.elems.get(i)?;
        (e.activo).then_some(())?;
        Some((m.dueno, e.accion?))
    });
    cerrar();
    if let Some((dueno, a)) = r {
        // SAFETY: el dueño es el panel; el mensaje se procesa después, fuera de este menú.
        unsafe { PostMessageW(dueno, WM_MENU_ACCION, a as usize, 0) };
    }
}

/// Teclas mientras el menú está abierto (las pasa el panel). Devuelve si la consumió.
pub(crate) fn tecla(vk: u16) -> bool {
    let mut elegido = None;
    let mut cerrar_ya = false;
    let hay = MENU.with(|m| {
        let Ok(mut g) = m.try_borrow_mut() else { return false };
        let Some(m) = g.as_mut() else { return false };
        let usables: Vec<usize> = (0..m.elems.len()).filter(|&i| m.elems[i].activo && !m.elems[i].es_separador()).collect();
        match vk {
            VK_UP | VK_DOWN if !usables.is_empty() => {
                let pos = m.hover.and_then(|h| usables.iter().position(|&u| u == h));
                let n = usables.len();
                let nueva = match (pos, vk == VK_DOWN) {
                    (None, true) => 0,
                    (None, false) => n - 1,
                    (Some(p), true) => (p + 1) % n,
                    (Some(p), false) => (p + n - 1) % n,
                };
                m.hover = Some(usables[nueva]);
                // SAFETY: ventana del menú.
                unsafe { InvalidateRect(m.h, std::ptr::null(), 0) };
            }
            VK_RETURN | VK_SPACE => elegido = m.hover,
            VK_ESCAPE | VK_LEFT | VK_MENU | VK_APPS | VK_TAB => cerrar_ya = true,
            _ => {}
        }
        true
    });
    if let Some(i) = elegido {
        elegir(i);
    } else if cerrar_ya {
        cerrar();
    }
    hay
}

/// Pinta el menú abierto en un PNG (para revisar el aspecto).
pub(crate) fn capturar(ruta: &str) -> bool {
    MENU.with(|m| {
        let g = m.borrow();
        let Some(m) = g.as_ref() else { return false };
        // SAFETY: contexto de la ventana del menú, liberado al final.
        let dc = unsafe { GetDC(m.h) };
        let mut l = Lienzo::nuevo(dc, m.ancho, m.alto, (m.esc * 96.0).round() as u32);
        m.pintar(&mut l);
        let ok = l.guardar_png(ruta);
        // SAFETY: obtenido arriba.
        unsafe { ReleaseDC(m.h, dc) };
        ok
    })
}

/// Para pruebas: marca la opción `i` como señalada.
pub(crate) fn senalar(i: usize) {
    MENU.with(|m| {
        if let Some(m) = m.borrow_mut().as_mut() {
            m.hover = Some(i);
        }
    });
}

unsafe extern "system" fn proc_menu(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let x = (lp & 0xFFFF) as i16 as i32;
    let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
    match msg {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(h, &mut ps);
            MENU.with(|m| {
                if let Ok(g) = m.try_borrow() {
                    if let Some(m) = g.as_ref().filter(|m| m.h == h) {
                        let mut l = Lienzo::nuevo(dc, m.ancho, m.alto, (m.esc * 96.0).round() as u32);
                        m.pintar(&mut l);
                        l.volcar(dc);
                    }
                }
            });
            EndPaint(h, &ps);
            return 0;
        }
        WM_MOUSEMOVE => {
            let mut p = POINT { x: 0, y: 0 };
            GetCursorPos(&mut p);
            MENU.with(|m| {
                if let Ok(mut g) = m.try_borrow_mut() {
                    if let Some(m) = g.as_mut().filter(|m| m.h == h) {
                        if (p.x - m.inicio.0).abs() > 2 || (p.y - m.inicio.1).abs() > 2 {
                            m.movido = true;
                        }
                        let nuevo = m.elem_en(x, y);
                        if nuevo != m.hover {
                            m.hover = nuevo;
                            InvalidateRect(h, std::ptr::null(), 0);
                        }
                    }
                }
            });
            return 0;
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK => {
            let dentro = MENU.with(|m| {
                let Ok(mut g) = m.try_borrow_mut() else { return false };
                let Some(m) = g.as_mut() else { return false };
                let d = x >= 0 && y >= 0 && x < m.ancho && y < m.alto;
                if d {
                    m.pulsado = true;
                }
                d
            });
            if !dentro {
                cerrar(); // clic fuera: se cierra y el clic no llega a nada más
            }
            return 0;
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let elegido = MENU.with(|m| {
                let g = m.try_borrow().ok()?;
                let m = g.as_ref()?;
                if !(m.pulsado || m.movido) {
                    return None;
                }
                m.elem_en(x, y)
            });
            if let Some(i) = elegido {
                elegir(i);
            }
            return 0;
        }
        WM_CAPTURECHANGED => {
            if lp as HWND != h {
                cerrar();
            }
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}
