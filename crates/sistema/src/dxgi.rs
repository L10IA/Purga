//! Nombre, LUID y memoria total de cada tarjeta gráfica con DXGI.
//!
//! windows-sys no trae las interfaces COM de DXGI: se carga dxgi.dll en tiempo de ejecución y se
//! llaman a mano las entradas de la tabla virtual (`IDXGIFactory1::EnumAdapters` y `IDXGIAdapter::GetDesc`).

use std::ffi::c_void;

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::FreeLibrary;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

use crate::Adaptador;

/// IID de IDXGIFactory1: {770aae78-f26f-4dba-a829-253c83d1b387}
const IID_FACTORY1: GUID = GUID::from_u128(0x770aae78_f26f_4dba_a829_253c83d1b387);
/// «Microsoft Basic Render Driver»: no es una tarjeta de verdad.
const MICROSOFT: u32 = 0x1414;

#[repr(C)]
struct DescAdaptador {
    descripcion: [u16; 128],
    fabricante: u32,
    dispositivo: u32,
    subsistema: u32,
    revision: u32,
    dedicada_video: usize,
    dedicada_sistema: usize,
    compartida_sistema: usize,
    luid_bajo: u32,
    luid_alto: i32,
}

type CrearFabrica = unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> i32;
type EnumAdapters = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
type GetDesc = unsafe extern "system" fn(*mut c_void, *mut DescAdaptador) -> i32;
type Release = unsafe extern "system" fn(*mut c_void) -> u32;

/// Entrada `i` de la tabla virtual de un objeto COM.
///
/// # Safety
/// `obj` debe ser un puntero COM vivo cuya tabla tenga al menos `i + 1` entradas.
unsafe fn metodo(obj: *mut c_void, i: usize) -> *const c_void {
    let tabla = *(obj as *const *const *const c_void);
    *tabla.add(i)
}

/// # Safety
/// `obj` debe ser un puntero COM vivo; se suelta una referencia.
unsafe fn soltar(obj: *mut c_void) {
    let f: Release = std::mem::transmute(metodo(obj, 2));
    f(obj);
}

/// Tarjetas gráficas reales (sin el adaptador básico de Microsoft). Vacío si DXGI no está.
pub(crate) fn adaptadores() -> Vec<Adaptador> {
    let mut v = Vec::new();
    let nombre: Vec<u16> = "dxgi.dll\0".encode_utf16().collect();
    // SAFETY: nombre terminado en cero; la biblioteca se libera al final.
    let dll = unsafe { LoadLibraryW(nombre.as_ptr()) };
    if dll.is_null() {
        return v;
    }
    // SAFETY: nombre de función terminado en cero.
    if let Some(f) = unsafe { GetProcAddress(dll, c"CreateDXGIFactory1".as_ptr().cast()) } {
        // SAFETY: la firma documentada de CreateDXGIFactory1.
        let crear: CrearFabrica = unsafe { std::mem::transmute(f) };
        let mut fab = std::ptr::null_mut();
        // SAFETY: IID válido y salida local.
        if unsafe { crear(&IID_FACTORY1, &mut fab) } >= 0 && !fab.is_null() {
            for i in 0..16u32 {
                let mut ad = std::ptr::null_mut();
                // SAFETY: IDXGIFactory1 viva; EnumAdapters es la entrada 7 (3 de IUnknown + 4 de IDXGIObject).
                let hr = unsafe {
                    let enumerar: EnumAdapters = std::mem::transmute(metodo(fab, 7));
                    enumerar(fab, i, &mut ad)
                };
                if hr < 0 || ad.is_null() {
                    break; // DXGI_ERROR_NOT_FOUND: no hay más
                }
                // SAFETY: estructura C de enteros y u16; todo ceros es válido.
                let mut d: DescAdaptador = unsafe { std::mem::zeroed() };
                // SAFETY: IDXGIAdapter vivo; GetDesc es la entrada 8 (7 heredadas + EnumOutputs).
                let ok = unsafe {
                    let desc: GetDesc = std::mem::transmute(metodo(ad, 8));
                    desc(ad, &mut d) >= 0
                };
                if ok && d.fabricante != MICROSOFT {
                    let fin = d.descripcion.iter().position(|&c| c == 0).unwrap_or(128);
                    let n = String::from_utf16_lossy(&d.descripcion[..fin]);
                    v.push(Adaptador {
                        nombre: limpiar_nombre(&n),
                        luid: ((d.luid_alto as u32 as u64) << 32) | d.luid_bajo as u64,
                        total: d.dedicada_video as u64,
                        comp_total: d.compartida_sistema as u64,
                        ..Default::default()
                    });
                }
                // SAFETY: adaptador devuelto por EnumAdapters.
                unsafe { soltar(ad) };
            }
            // SAFETY: fábrica creada arriba.
            unsafe { soltar(fab) };
        }
    }
    // SAFETY: cargada arriba; ya no queda ningún objeto suyo vivo.
    unsafe { FreeLibrary(dll) };
    v
}

/// «NVIDIA GeForce RTX(TM) 4070» → «NVIDIA GeForce RTX 4070».
pub(crate) fn limpiar_nombre(n: &str) -> String {
    let s = n.replace("(TM)", "").replace("(R)", "");
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.is_empty() {
        "GPU".to_string()
    } else {
        s
    }
}

#[cfg(test)]
mod pruebas {
    #[test]
    fn nombres_limpios() {
        assert_eq!(super::limpiar_nombre("Intel(R) UHD Graphics 770"), "Intel UHD Graphics 770");
        assert_eq!(super::limpiar_nombre("AMD Radeon(TM)  RX 7800 XT "), "AMD Radeon RX 7800 XT");
        assert_eq!(super::limpiar_nombre("  "), "GPU");
    }
}
