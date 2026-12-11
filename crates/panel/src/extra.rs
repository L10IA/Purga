//! Dibujo y utilidades genéricas que no están en `dibujo` (candidatas a moverse allí):
//! área con degradado vertical, imagen PNG incrustada, texto sin elipsis, colores de la barra
//! de título y del borde, y portapapeles.

use std::ffi::c_void;
use std::ptr::null_mut;

use dibujo::{Color, Lienzo, Rect};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{DrawTextW, SelectObject, SetTextColor, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HFONT};
use windows_sys::Win32::Graphics::GdiPlus::*;
use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::Shell::SHCreateMemStream;

const CF_UNICODETEXT: u32 = 13;

/// GDI usa 0x00BBGGRR.
pub(crate) const fn colorref(c: Color) -> u32 {
    ((c >> 16) & 0xFF) | (c & 0xFF00) | ((c & 0xFF) << 16)
}

pub(crate) fn wz(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Gráficos GDI+ propios sobre el contexto del lienzo (para lo que `Lienzo` no expone).
struct Graficos(*mut GpGraphics);

impl Graficos {
    fn de(l: &Lienzo) -> Option<Self> {
        let mut g = null_mut();
        // SAFETY: contexto del lienzo, vivo mientras dure este objeto.
        let ok = unsafe { GdipCreateFromHDC(l.hdc(), &mut g) } == 0 && !g.is_null();
        ok.then(|| {
            // SAFETY: gráficos recién creados.
            unsafe {
                GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
                GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
            }
            Graficos(g)
        })
    }
}

impl Drop for Graficos {
    fn drop(&mut self) {
        // SAFETY: creados en `de`.
        unsafe { GdipDeleteGraphics(self.0) };
    }
}

/// Área bajo una línea rellena con un degradado vertical de `arriba` (en `y0`) a `abajo` (en `y1`).
pub(crate) fn area_degradada(l: &Lienzo, puntos: &[(f32, f32)], base: f32, y0: f32, y1: f32, arriba: Color, abajo: Color) {
    if puntos.len() < 2 || y1 <= y0 {
        return;
    }
    let Some(g) = Graficos::de(l) else { return };
    let (x0, x1) = (puntos[0].0, puntos[puntos.len() - 1].0);
    let caja = RectF { X: x0.min(x1) - 1.0, Y: y0 - 1.0, Width: (x1 - x0).abs() + 2.0, Height: y1 - y0 + 2.0 };
    // SAFETY: camino y pincel propios, borrados aquí.
    unsafe {
        let mut p = null_mut();
        GdipCreatePath(FillModeAlternate, &mut p);
        GdipAddPathLine(p, x0, base, puntos[0].0, puntos[0].1);
        for w in puntos.windows(2) {
            GdipAddPathLine(p, w[0].0, w[0].1, w[1].0, w[1].1);
        }
        GdipAddPathLine(p, x1, puntos[puntos.len() - 1].1, x1, base);
        GdipClosePathFigure(p);
        let mut b = null_mut();
        // 1 = LinearGradientModeVertical; 3 = WrapModeTileFlipXY (sin costuras en los bordes).
        if GdipCreateLineBrushFromRect(&caja, arriba, abajo, 1, 3, &mut b) == 0 {
            GdipFillPath(g.0, b.cast(), p);
            GdipDeleteBrush(b.cast());
        }
        GdipDeletePath(p);
    }
}

/// Texto de una línea sin «…» (para el campo de búsqueda, que se desplaza).
pub(crate) fn texto_crudo(l: &Lienzo, s: &str, f: HFONT, x: i32, r: Rect, c: Color) {
    if s.is_empty() {
        return;
    }
    let t: Vec<u16> = s.encode_utf16().collect();
    let mut rc = windows_sys::Win32::Foundation::RECT { left: x, top: r.y, right: x + 100_000, bottom: r.y + r.h };
    // SAFETY: contexto del lienzo; se restaura la letra anterior.
    unsafe {
        let antes = SelectObject(l.hdc(), f as _);
        SetTextColor(l.hdc(), colorref(c));
        DrawTextW(l.hdc(), t.as_ptr(), t.len() as i32, &mut rc, DT_SINGLELINE | DT_NOPREFIX | DT_VCENTER);
        SelectObject(l.hdc(), antes);
    }
}

/// Imagen decodificada por GDI+ (PNG incrustado en el programa).
pub(crate) struct Imagen {
    bmp: *mut GpBitmap,
    flujo: *mut c_void,
}

impl Imagen {
    pub fn de_bytes(b: &[u8]) -> Option<Self> {
        // SAFETY: copia los bytes en un flujo en memoria propio.
        let flujo = unsafe { SHCreateMemStream(b.as_ptr(), b.len() as u32) };
        if flujo.is_null() {
            return None;
        }
        let mut bmp = null_mut();
        // SAFETY: flujo válido; GDI+ ya debe estar iniciado (dibujo::iniciar).
        if unsafe { GdipCreateBitmapFromStream(flujo, &mut bmp) } != 0 || bmp.is_null() {
            soltar(flujo);
            return None;
        }
        Some(Imagen { bmp, flujo })
    }

    /// La pinta escalada con buena calidad.
    pub fn pintar(&self, l: &Lienzo, r: Rect) {
        let Some(g) = Graficos::de(l) else { return };
        // SAFETY: imagen y gráficos válidos. 7 = InterpolationModeHighQualityBicubic.
        unsafe {
            GdipSetInterpolationMode(g.0, 7);
            GdipDrawImageRectI(g.0, self.bmp.cast(), r.x, r.y, r.w, r.h);
        }
    }
}

fn soltar(obj: *mut c_void) {
    // SAFETY: objeto COM vivo; IUnknown::Release es la entrada 2 de su tabla.
    unsafe {
        let tabla = *(obj as *const *const usize);
        let f: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*tabla.add(2));
        f(obj);
    }
}

impl Drop for Imagen {
    fn drop(&mut self) {
        // SAFETY: creados en `de_bytes`; la imagen se suelta antes que su flujo.
        unsafe { GdipDisposeImage(self.bmp.cast()) };
        soltar(self.flujo);
    }
}

/// Colores de la barra de título y del borde (Windows 11), como la versión C#.
pub(crate) fn colores_marco(h: HWND, titulo: Color, borde: Color) {
    let t = colorref(titulo);
    let b = colorref(borde);
    // SAFETY: atributos documentados (35 = color del título, 34 = color del borde) con su tamaño.
    unsafe {
        DwmSetWindowAttribute(h, 35, (&t as *const u32).cast(), 4);
        DwmSetWindowAttribute(h, 34, (&b as *const u32).cast(), 4);
    }
}

/// Esquinas redondeadas pequeñas (menús) en Windows 11.
pub(crate) fn esquinas_pequenas(h: HWND) {
    let v: i32 = 3; // DWMWCP_ROUNDSMALL
    // SAFETY: atributo 33 = preferencia de esquinas, con su tamaño.
    unsafe { DwmSetWindowAttribute(h, 33, (&v as *const i32).cast(), 4) };
}

/// Copia texto al portapapeles.
pub(crate) fn copiar(h: HWND, s: &str) -> bool {
    let w = wz(s);
    // SAFETY: el portapapeles se abre y se cierra aquí; la memoria pasa a ser del sistema al dársela.
    unsafe {
        if OpenClipboard(h) == 0 {
            return false;
        }
        EmptyClipboard();
        let mem = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
        let mut ok = false;
        if !mem.is_null() {
            let p = GlobalLock(mem) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                GlobalUnlock(mem);
                ok = !SetClipboardData(CF_UNICODETEXT, mem).is_null();
            }
        }
        CloseClipboard();
        ok
    }
}

/// Texto del portapapeles, si hay.
pub(crate) fn pegar(h: HWND) -> Option<String> {
    // SAFETY: el portapapeles se abre y se cierra aquí; el texto se copia antes de soltarlo.
    unsafe {
        if OpenClipboard(h) == 0 {
            return None;
        }
        let mut res = None;
        let mem = GetClipboardData(CF_UNICODETEXT);
        if !mem.is_null() {
            let p = GlobalLock(mem) as *const u16;
            if !p.is_null() {
                let mut n = 0usize;
                while n < (1 << 20) && *p.add(n) != 0 {
                    n += 1;
                }
                res = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                GlobalUnlock(mem);
            }
        }
        CloseClipboard();
        res
    }
}

