//! Dibujo común del widget y del panel: colores, letras y un lienzo con doble búfer.
//!
//! Las formas (rectángulos redondeados, arcos, áreas) se pintan con GDI+ con suavizado;
//! el texto con GDI (`DrawTextW`, ClearType), que se ve más nítido en letras pequeñas.
//!
//! Uso típico en `WM_PAINT`:
//! ```ignore
//! let mut ps = std::mem::zeroed(); let hdc = BeginPaint(h, &mut ps);
//! let mut l = Lienzo::nuevo(hdc, ancho, alto, dpi);
//! l.limpiar(tema::FONDO);
//! l.redondo(Rect::new(10, 10, 100, 40), 8.0, tema::SUPERFICIE);
//! l.texto("Hola", fuentes.cuerpo, Rect::new(20, 10, 80, 40), tema::TEXTO, Alin::IZQ | Alin::MEDIO);
//! l.volcar(hdc);
//! EndPaint(h, &ps);
//! ```
#![allow(clippy::missing_safety_doc)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::null_mut;
use std::sync::Once;

use windows_sys::Win32::Foundation::{HWND, RECT, SIZE};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Graphics::GdiPlus::*;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL, HICON};

/// Color en formato 0xAARRGGBB.
pub type Color = u32;

/// Colores de Purga (los mismos que la versión anterior).
pub mod tema {
    use super::Color;
    pub const FONDO: Color = 0xFF0C0E13;
    pub const SUPERFICIE: Color = 0xFF14171F;
    pub const SUPERFICIE2: Color = 0xFF1D212C;
    pub const BORDE: Color = 0xFF252A37;
    pub const TEXTO: Color = 0xFFEAEDF4;
    pub const TEXTO_TENUE: Color = 0xFF929AAC;
    pub const TEXTO_DEBIL: Color = 0xFF5C6477;
    pub const RAM: Color = 0xFF2DD4BF;
    pub const GPU: Color = 0xFFA78BFA;
    pub const CPU: Color = 0xFF60A5FA;
    pub const PELIGRO: Color = 0xFFF43F5E;
    pub const OK: Color = 0xFF34D399;
    pub const AVISO: Color = 0xFFFBBF24;
    // Colores de cada proveedor de IA (los de Tokenmeter).
    pub const CLAUDE: Color = 0xFFE0805A;
    pub const CODEX: Color = 0xFF3FC79A;
    pub const ANTIGRAVITY: Color = 0xFF7F8CF5;
}

/// Mismo color con otra transparencia (0 = invisible, 255 = opaco).
pub const fn alfa(c: Color, a: u32) -> Color {
    (c & 0x00FF_FFFF) | ((if a > 255 { 255 } else { a }) << 24)
}

/// Mezcla dos colores opacos: `t` = 0 da `a`, `t` = 1 da `b`.
pub fn mezclar(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    let c = |s: u32| {
        let x = ((a >> s) & 0xFF) as f32;
        let y = ((b >> s) & 0xFF) as f32;
        ((x + (y - x) * t).round() as u32) << s
    };
    0xFF00_0000 | c(16) | c(8) | c(0)
}

/// GDI usa 0x00BBGGRR.
const fn colorref(c: Color) -> u32 {
    ((c >> 16) & 0xFF) | (c & 0xFF00) | ((c & 0xFF) << 16)
}

pub fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Arranca GDI+ (una sola vez por proceso). Llamarlo antes de crear ventanas.
pub fn iniciar() {
    static UNA: Once = Once::new();
    UNA.call_once(|| {
        let mut token = 0usize;
        let entrada = GdiplusStartupInput { GdiplusVersion: 1, DebugEventCallback: 0, SuppressBackgroundThread: 0, SuppressExternalCodecs: 0 };
        // SAFETY: estructuras locales válidas; GDI+ queda vivo hasta que acaba el proceso.
        unsafe { GdiplusStartup(&mut token, &entrada, null_mut()) };
    });
}

/// Píxeles de la pantalla de la ventana (96 = 100 %).
pub fn dpi_de(h: HWND) -> u32 {
    // SAFETY: si la ventana no existe devuelve 0.
    let d = unsafe { GetDpiForWindow(h) };
    if d == 0 { 96 } else { d }
}

/// Esquinas redondeadas de Windows 11 y barra de título oscura.
pub fn estilo_ventana(h: HWND, redondear: bool) {
    let oscuro: i32 = 1;
    let esquinas: i32 = if redondear { 2 } else { 0 }; // DWMWCP_ROUND / DEFAULT
    // SAFETY: atributos documentados (20 = modo oscuro, 33 = esquinas), con su tamaño.
    unsafe {
        DwmSetWindowAttribute(h, 20, (&oscuro as *const i32).cast(), 4);
        DwmSetWindowAttribute(h, 33, (&esquinas as *const i32).cast(), 4);
    }
}

// ------------------------------------------------------------------ rectángulos

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub const fn derecha(&self) -> i32 {
        self.x + self.w
    }
    pub const fn abajo(&self) -> i32 {
        self.y + self.h
    }
    pub const fn contiene(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    /// Encoge (o agranda con valores negativos) por los cuatro lados.
    pub const fn encoger(&self, dx: i32, dy: i32) -> Self {
        Self { x: self.x + dx, y: self.y + dy, w: self.w - 2 * dx, h: self.h - 2 * dy }
    }
    pub const fn win(&self) -> RECT {
        RECT { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}

// ------------------------------------------------------------------ letras

/// Letras del programa al tamaño de la pantalla (equivalen a las de la versión C#).
#[derive(Clone, Copy)]
pub struct Fuentes {
    /// Segoe UI Semibold 14
    pub titulo: HFONT,
    /// Segoe UI Semibold 18
    pub grande: HFONT,
    /// Segoe UI Semibold 12
    pub media: HFONT,
    /// Segoe UI 9,5
    pub cuerpo: HFONT,
    /// Segoe UI Semibold 9,5
    pub cuerpo_semi: HFONT,
    /// Segoe UI 8,5
    pub pequena: HFONT,
    /// Segoe UI Semibold 8,5
    pub pequena_semi: HFONT,
    /// Segoe UI Semibold 7,5 (etiquetas en mayúsculas)
    pub etiqueta: HFONT,
    /// Segoe Fluent Icons (o MDL2) 10
    pub glifo: HFONT,
    /// Segoe Fluent Icons (o MDL2) 8
    pub glifo_peq: HFONT,
}

fn fuente(cara: &str, pt: f32, peso: i32, dpi: u32) -> HFONT {
    let c = w(cara);
    let alto = -((pt * dpi as f32 / 72.0).round() as i32);
    // SAFETY: nombre terminado en cero. 5 = CLEARTYPE_QUALITY.
    unsafe { CreateFontW(alto, 0, 0, 0, peso, 0, 0, 0, 1, 0, 0, 5, 0, c.as_ptr()) }
}

/// Letra a medida: `pt` en puntos, `peso` 400 normal / 600 seminegrita. Borrarla con `DeleteObject`.
pub fn crear_fuente(cara: &str, pt: f32, peso: i32, dpi: u32) -> HFONT {
    fuente(cara, pt, peso, dpi)
}

fn existe_fuente(cara: &str) -> bool {
    let f = fuente(cara, 10.0, 400, 96);
    let mut nombre = [0u16; 64];
    // SAFETY: contexto de pantalla liberado al final; búfer con su largo.
    let ok = unsafe {
        let dc = GetDC(null_mut());
        let antes = SelectObject(dc, f as _);
        let n = GetTextFaceW(dc, nombre.len() as i32, nombre.as_mut_ptr());
        SelectObject(dc, antes);
        ReleaseDC(null_mut(), dc);
        DeleteObject(f as _);
        n > 0 && String::from_utf16_lossy(&nombre[..(n as usize).saturating_sub(1)]).eq_ignore_ascii_case(cara)
    };
    ok
}

impl Fuentes {
    pub fn crear(dpi: u32) -> Self {
        let glifos = if existe_fuente("Segoe Fluent Icons") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" };
        Self {
            titulo: fuente("Segoe UI Semibold", 14.0, 600, dpi),
            grande: fuente("Segoe UI Semibold", 18.0, 600, dpi),
            media: fuente("Segoe UI Semibold", 12.0, 600, dpi),
            cuerpo: fuente("Segoe UI", 9.5, 400, dpi),
            cuerpo_semi: fuente("Segoe UI Semibold", 9.5, 600, dpi),
            pequena: fuente("Segoe UI", 8.5, 400, dpi),
            pequena_semi: fuente("Segoe UI Semibold", 8.5, 600, dpi),
            etiqueta: fuente("Segoe UI Semibold", 7.5, 600, dpi),
            glifo: fuente(glifos, 10.0, 400, dpi),
            glifo_peq: fuente(glifos, 8.0, 400, dpi),
        }
    }
    pub fn borrar(self) {
        for f in [
            self.titulo, self.grande, self.media, self.cuerpo, self.cuerpo_semi, self.pequena, self.pequena_semi, self.etiqueta,
            self.glifo, self.glifo_peq,
        ] {
            // SAFETY: creadas por `crear`; quien llama ya no las usa.
            unsafe { DeleteObject(f as _) };
        }
    }
}

/// Alineación del texto (se combinan con `|`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Alin(u32);
impl Alin {
    pub const IZQ: Alin = Alin(0);
    pub const CENTRO: Alin = Alin(DT_CENTER);
    pub const DER: Alin = Alin(DT_RIGHT);
    /// Centrado en vertical.
    pub const MEDIO: Alin = Alin(DT_VCENTER);
    pub const ABAJO: Alin = Alin(DT_BOTTOM);
}
impl std::ops::BitOr for Alin {
    type Output = Alin;
    fn bitor(self, o: Alin) -> Alin {
        Alin(self.0 | o.0)
    }
}

// ------------------------------------------------------------------ lienzo

/// Superficie de dibujo en memoria del tamaño de la ventana. Se pinta y luego se vuelca de una vez.
pub struct Lienzo {
    dc: HDC,
    bmp: HBITMAP,
    antes: HGDIOBJ,
    g: *mut GpGraphics,
    pub ancho: i32,
    pub alto: i32,
    /// dpi / 96
    pub escala: f32,
}

impl Lienzo {
    pub fn nuevo(hdc_ventana: HDC, ancho: i32, alto: i32, dpi: u32) -> Self {
        let (ancho, alto) = (ancho.max(1), alto.max(1));
        // SAFETY: objetos GDI propios, liberados en Drop.
        unsafe {
            let dc = CreateCompatibleDC(hdc_ventana);
            let bmp = CreateCompatibleBitmap(hdc_ventana, ancho, alto);
            let antes = SelectObject(dc, bmp as _);
            SetBkMode(dc, TRANSPARENT as _);
            let mut g = null_mut();
            GdipCreateFromHDC(dc, &mut g);
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
            Self { dc, bmp, antes, g, ancho, alto, escala: dpi as f32 / 96.0 }
        }
    }

    /// Escala un tamaño pensado para 100 %.
    pub fn s(&self, v: f32) -> i32 {
        (v * self.escala).round() as i32
    }
    pub fn sf(&self, v: f32) -> f32 {
        v * self.escala
    }

    /// Contexto GDI del lienzo, por si hace falta algo que no esté aquí.
    pub fn hdc(&self) -> HDC {
        self.dc
    }

    fn pincel<R>(&self, c: Color, f: impl FnOnce(*mut GpBrush) -> R) -> R {
        let mut b = null_mut();
        // SAFETY: el pincel se crea y se borra aquí.
        unsafe {
            GdipCreateSolidFill(c, &mut b);
            let r = f(b.cast());
            GdipDeleteBrush(b.cast());
            r
        }
    }

    fn pluma<R>(&self, c: Color, grosor: f32, redonda: bool, f: impl FnOnce(*mut GpPen) -> R) -> R {
        let mut p = null_mut();
        // SAFETY: la pluma se crea y se borra aquí.
        unsafe {
            GdipCreatePen1(c, grosor, UnitPixel, &mut p);
            if redonda {
                GdipSetPenStartCap(p, LineCapRound);
                GdipSetPenEndCap(p, LineCapRound);
            }
            let r = f(p);
            GdipDeletePen(p);
            r
        }
    }

    fn camino_redondo(r: Rect, radio: f32) -> *mut GpPath {
        let mut p = null_mut();
        let (x, y, an, al) = (r.x as f32, r.y as f32, r.w as f32, r.h as f32);
        let d = (radio * 2.0).min(an).min(al);
        // SAFETY: camino propio; quien llama lo borra.
        unsafe {
            GdipCreatePath(FillModeAlternate, &mut p);
            if d < 1.0 {
                GdipAddPathLine(p, x, y, x + an, y);
                GdipAddPathLine(p, x + an, y, x + an, y + al);
                GdipAddPathLine(p, x + an, y + al, x, y + al);
            } else {
                GdipAddPathArc(p, x, y, d, d, 180.0, 90.0);
                GdipAddPathArc(p, x + an - d, y, d, d, 270.0, 90.0);
                GdipAddPathArc(p, x + an - d, y + al - d, d, d, 0.0, 90.0);
                GdipAddPathArc(p, x, y + al - d, d, d, 90.0, 90.0);
            }
            GdipClosePathFigure(p);
        }
        p
    }

    pub fn limpiar(&mut self, c: Color) {
        // SAFETY: gráficos propios.
        unsafe { GdipGraphicsClear(self.g, c) };
    }

    pub fn rect(&mut self, r: Rect, c: Color) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        let g = self.g;
        // SAFETY: gráficos y pincel válidos.
        self.pincel(c, |b| unsafe { GdipFillRectangle(g, b, r.x as f32, r.y as f32, r.w as f32, r.h as f32) });
    }

    /// Rectángulo relleno con esquinas redondeadas (radio ya escalado).
    pub fn redondo(&mut self, r: Rect, radio: f32, c: Color) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        let (g, p) = (self.g, Self::camino_redondo(r, radio));
        // SAFETY: camino creado arriba y borrado aquí.
        self.pincel(c, |b| unsafe {
            GdipFillPath(g, b, p);
            GdipDeletePath(p);
        });
    }

    /// Borde de un rectángulo redondeado.
    pub fn borde_redondo(&mut self, r: Rect, radio: f32, c: Color, grosor: f32) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        // El trazo de 1 px queda nítido si va por el centro del píxel.
        let rr = Rect::new(r.x, r.y, r.w - 1, r.h - 1);
        let (g, p) = (self.g, Self::camino_redondo(rr, radio));
        // SAFETY: camino creado arriba y borrado aquí.
        self.pluma(c, grosor, false, |pl| unsafe {
            GdipDrawPath(g, pl, p);
            GdipDeletePath(p);
        });
    }

    pub fn circulo(&mut self, cx: f32, cy: f32, radio: f32, c: Color) {
        let g = self.g;
        // SAFETY: gráficos y pincel válidos.
        self.pincel(c, |b| unsafe { GdipFillEllipse(g, b, cx - radio, cy - radio, radio * 2.0, radio * 2.0) });
    }

    /// Arco con puntas redondeadas. Ángulos en grados, 0 = las 3 en punto, sentido horario.
    pub fn arco(&mut self, cx: f32, cy: f32, radio: f32, inicio: f32, barrido: f32, grosor: f32, c: Color) {
        if barrido.abs() < 0.01 {
            return;
        }
        let g = self.g;
        // SAFETY: gráficos y pluma válidos.
        self.pluma(c, grosor, true, |p| unsafe { GdipDrawArc(g, p, cx - radio, cy - radio, radio * 2.0, radio * 2.0, inicio, barrido) });
    }

    pub fn linea(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, grosor: f32, c: Color) {
        let g = self.g;
        // SAFETY: gráficos y pluma válidos.
        self.pluma(c, grosor, true, |p| unsafe { GdipDrawLine(g, p, x1, y1, x2, y2) });
    }

    /// Línea que une varios puntos.
    pub fn polilinea(&mut self, puntos: &[(f32, f32)], grosor: f32, c: Color) {
        if puntos.len() < 2 {
            return;
        }
        let g = self.g;
        let mut p = null_mut();
        // SAFETY: camino propio, borrado aquí.
        unsafe {
            GdipCreatePath(FillModeAlternate, &mut p);
            for w in puntos.windows(2) {
                GdipAddPathLine(p, w[0].0, w[0].1, w[1].0, w[1].1);
            }
        }
        // SAFETY: camino creado arriba.
        self.pluma(c, grosor, true, |pl| unsafe {
            GdipDrawPath(g, pl, p);
            GdipDeletePath(p);
        });
    }

    /// Área rellena bajo una línea: une los puntos y baja hasta `base` (y de abajo).
    pub fn area(&mut self, puntos: &[(f32, f32)], base: f32, c: Color) {
        if puntos.len() < 2 {
            return;
        }
        let g = self.g;
        let mut p = null_mut();
        let (primero, ultimo) = (puntos[0], puntos[puntos.len() - 1]);
        // SAFETY: camino propio, borrado aquí.
        unsafe {
            GdipCreatePath(FillModeAlternate, &mut p);
            GdipAddPathLine(p, primero.0, base, primero.0, primero.1);
            for w in puntos.windows(2) {
                GdipAddPathLine(p, w[0].0, w[0].1, w[1].0, w[1].1);
            }
            GdipAddPathLine(p, ultimo.0, ultimo.1, ultimo.0, base);
            GdipClosePathFigure(p);
        }
        // SAFETY: camino creado arriba.
        self.pincel(c, |b| unsafe {
            GdipFillPath(g, b, p);
            GdipDeletePath(p);
        });
    }

    /// Texto de una línea, con «…» si no cabe. El color se toma opaco.
    pub fn texto(&mut self, s: &str, f: HFONT, r: Rect, c: Color, alin: Alin) {
        if s.is_empty() || r.w <= 0 {
            return;
        }
        let t: Vec<u16> = s.encode_utf16().collect();
        let mut rc = r.win();
        // SAFETY: contexto propio; se restaura la letra anterior.
        unsafe {
            let antes = SelectObject(self.dc, f as _);
            SetTextColor(self.dc, colorref(c));
            DrawTextW(self.dc, t.as_ptr(), t.len() as i32, &mut rc, DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS | alin.0);
            SelectObject(self.dc, antes);
        }
    }

    /// Ancho en píxeles de un texto.
    pub fn medir(&self, s: &str, f: HFONT) -> i32 {
        medir_en(self.dc, s, f)
    }

    /// Icono pequeño (de `icono_de_archivo`) en un cuadrado de `tam` píxeles.
    pub fn icono(&mut self, ic: HICON, x: i32, y: i32, tam: i32) {
        if ic.is_null() {
            return;
        }
        // SAFETY: el icono lo guarda la caché y sigue vivo.
        unsafe { DrawIconEx(self.dc, x, y, ic, tam, tam, 0, null_mut(), DI_NORMAL) };
    }

    /// Limita lo que se pinta a este rectángulo (formas y texto).
    pub fn recortar(&mut self, r: Rect) {
        // SAFETY: gráficos y contexto propios. 0 = CombineModeReplace.
        unsafe {
            GdipSetClipRectI(self.g, r.x, r.y, r.w, r.h, 0);
            let rg = CreateRectRgn(r.x, r.y, r.derecha(), r.abajo());
            SelectClipRgn(self.dc, rg);
            DeleteObject(rg as _);
        }
    }

    pub fn quitar_recorte(&mut self) {
        // SAFETY: gráficos y contexto propios.
        unsafe {
            GdipResetClip(self.g);
            SelectClipRgn(self.dc, null_mut());
        }
    }

    /// Guarda lo pintado como PNG (para revisar el aspecto sin abrir la ventana). Devuelve si lo logró.
    pub fn guardar_png(&self, ruta: &str) -> bool {
        let Some(png) = codificador_png() else { return false };
        let r = w(ruta);
        // SAFETY: el mapa de bits se crea a partir del propio y se libera aquí.
        unsafe {
            GdipFlush(self.g, 1);
            // GDI+ no admite un mapa de bits que esté metido en un contexto: se saca un momento.
            SelectObject(self.dc, self.antes);
            let mut img = null_mut();
            let st = GdipCreateBitmapFromHBITMAP(self.bmp, null_mut(), &mut img);
            SelectObject(self.dc, self.bmp as _);
            if st != 0 {
                return false;
            }
            let ok = GdipSaveImageToFile(img.cast(), r.as_ptr(), &png, std::ptr::null()) == 0;
            GdipDisposeImage(img.cast());
            ok
        }
    }

    /// Copia el lienzo a la ventana.
    pub fn volcar(&self, hdc_destino: HDC) {
        // SAFETY: ambos contextos son válidos durante WM_PAINT.
        unsafe { BitBlt(hdc_destino, 0, 0, self.ancho, self.alto, self.dc, 0, 0, SRCCOPY) };
    }
}

impl Drop for Lienzo {
    fn drop(&mut self) {
        // SAFETY: objetos creados en `nuevo` y usados solo por este lienzo.
        unsafe {
            GdipDeleteGraphics(self.g);
            SelectObject(self.dc, self.antes);
            DeleteObject(self.bmp as _);
            DeleteDC(self.dc);
        }
    }
}

/// Identificador del codificador PNG instalado en GDI+.
fn codificador_png() -> Option<windows_sys::core::GUID> {
    let (mut n, mut tam) = (0u32, 0u32);
    // SAFETY: GDI+ rellena un búfer del tamaño que él mismo indica; los punteros apuntan dentro de él.
    unsafe {
        if GdipGetImageEncodersSize(&mut n, &mut tam) != 0 || n == 0 || tam == 0 {
            return None;
        }
        let mut buf = vec![0u64; (tam as usize).div_ceil(8)];
        let info = buf.as_mut_ptr() as *mut ImageCodecInfo;
        if GdipGetImageEncoders(n, tam, info) != 0 {
            return None;
        }
        for i in 0..n as usize {
            let c = &*info.add(i);
            if c.MimeType.is_null() {
                continue;
            }
            let mut largo = 0;
            while *c.MimeType.add(largo) != 0 {
                largo += 1;
            }
            if String::from_utf16_lossy(std::slice::from_raw_parts(c.MimeType, largo)) == "image/png" {
                return Some(c.Clsid);
            }
        }
        None
    }
}

/// Ancho de un texto sin lienzo (por ejemplo, para calcular columnas).
pub fn medir_en(dc: HDC, s: &str, f: HFONT) -> i32 {
    let t: Vec<u16> = s.encode_utf16().collect();
    let mut sz = SIZE { cx: 0, cy: 0 };
    // SAFETY: contexto válido; se restaura la letra anterior.
    unsafe {
        let antes = SelectObject(dc, f as _);
        GetTextExtentPoint32W(dc, t.as_ptr(), t.len() as i32, &mut sz);
        SelectObject(dc, antes);
    }
    sz.cx
}

// ------------------------------------------------------------------ iconos de programas

thread_local! {
    static ICONOS: RefCell<HashMap<String, usize>> = RefCell::new(HashMap::new());
}

/// Icono pequeño del ejecutable (guardado en caché; nulo si no tiene).
pub fn icono_de_archivo(ruta: &str) -> HICON {
    if ruta.is_empty() {
        return null_mut();
    }
    ICONOS.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(&h) = c.get(ruta) {
            return h as HICON;
        }
        let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
        let r = w(ruta);
        // SAFETY: ruta terminada en cero y estructura con su tamaño.
        let ok = unsafe { SHGetFileInfoW(r.as_ptr(), 0, &mut info, size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_SMALLICON) };
        let h = if ok != 0 { info.hIcon } else { null_mut() };
        if c.len() > 2000 {
            for (_, v) in c.drain() {
                // SAFETY: iconos creados por SHGetFileInfoW y ya sin uso.
                unsafe { DestroyIcon(v as HICON) };
            }
        }
        c.insert(ruta.to_string(), h as usize);
        h
    })
}

// ------------------------------------------------------------------ números

/// 1234567 → «1.234.567».
pub fn miles(n: i64) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3 + 1);
    if n < 0 {
        out.push('-');
    }
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(ch);
    }
    out
}

/// Bytes legibles: «512 MB», «3,25 GB».
pub fn bytes(b: u64) -> String {
    let mb = b as f64 / 1_048_576.0;
    if mb < 1.0 {
        format!("{:.1} MB", mb).replace('.', ",")
    } else if mb < 1000.0 {
        format!("{:.0} MB", mb)
    } else {
        format!("{:.2} GB", mb / 1024.0).replace('.', ",")
    }
}

/// Gigas con un decimal: «15,8 GB».
pub fn gb(b: u64) -> String {
    format!("{:.1} GB", b as f64 / 1_073_741_824.0).replace('.', ",")
}

/// Tokens abreviados: 1,2 M · 834 k · 950.
pub fn corto(n: i64) -> String {
    let a = n.unsigned_abs() as f64;
    let s = if a >= 1e9 {
        format!("{:.1} mil M", a / 1e9)
    } else if a >= 1e6 {
        format!("{:.1} M", a / 1e6)
    } else if a >= 1e4 {
        format!("{:.0} k", a / 1e3)
    } else {
        return miles(n);
    };
    let s = s.replace('.', ",");
    if n < 0 { format!("-{s}") } else { s }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn miles_con_puntos() {
        assert_eq!(miles(0), "0");
        assert_eq!(miles(999), "999");
        assert_eq!(miles(1000), "1.000");
        assert_eq!(miles(124506666), "124.506.666");
        assert_eq!(miles(-1234), "-1.234");
    }

    #[test]
    fn bytes_legibles() {
        assert_eq!(bytes(512 * 1024 * 1024), "512 MB");
        assert_eq!(bytes(3 * 1024 * 1024 * 1024 + 256 * 1024 * 1024), "3,25 GB");
        assert_eq!(gb(17_000_000_000), "15,8 GB");
    }

    #[test]
    fn mezcla_y_alfa() {
        assert_eq!(alfa(0xFF112233, 0x80), 0x80112233);
        assert_eq!(mezclar(0xFF000000, 0xFFFFFFFF, 0.5), 0xFF808080);
        assert_eq!(colorref(0xFF112233), 0x00332211);
    }

    #[test]
    fn abreviados() {
        assert_eq!(corto(950), "950");
        assert_eq!(corto(834_000), "834 k");
        assert_eq!(corto(1_250_000), "1,2 M");
    }
}

#[cfg(test)]
mod prueba_png {
    use super::*;
    #[test]
    fn guarda_png() {
        iniciar();
        // SAFETY: contexto de pantalla liberado al final.
        let dc = unsafe { GetDC(null_mut()) };
        let mut l = Lienzo::nuevo(dc, 40, 30, 96);
        l.limpiar(tema::FONDO);
        l.redondo(Rect::new(4, 4, 30, 20), 6.0, tema::RAM);
        let ruta = std::env::temp_dir().join("purga_prueba.png");
        let ok = l.guardar_png(&ruta.to_string_lossy());
        drop(l);
        unsafe { ReleaseDC(null_mut(), dc) };
        assert!(ok, "no se guardó el PNG");
        assert!(std::fs::metadata(&ruta).map(|m| m.len() > 50).unwrap_or(false));
        let _ = std::fs::remove_file(ruta);
    }
}
