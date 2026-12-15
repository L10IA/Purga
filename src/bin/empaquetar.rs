//! Mete el icono, el manifiesto y la ficha de versión dentro del .exe ya compilado.
//! Uso: empaquetar <programa.exe> <icono.ico> <descripción> <versión, p. ej. 3.0>
use std::iter::once;
use windows_sys::Win32::System::LibraryLoader::{BeginUpdateResourceW, EndUpdateResourceW, UpdateResourceW};

const MANIFIESTO: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<assemblyIdentity version="{version}.0.0" name="{nombre}" type="win32"/>
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
<requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
<dependency><dependentAssembly><assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
 processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/></dependentAssembly></dependency>
<compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
<supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility>
<application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
<dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
<longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
</windowsSettings></application></assembly>"#;

const ICONO: u16 = 3;
const GRUPO_ICONO: u16 = 14;
const VERSION: u16 = 16;
const MANIFIESTO_TIPO: u16 = 24;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let [_, exe, ico, descripcion, numero] = &a[..] else { panic!("uso: empaquetar <programa.exe> <icono.ico> <descripción> <versión>") };
    let nombre = std::path::Path::new(exe).file_stem().expect("falta el nombre del programa").to_string_lossy().into_owned();
    let manifiesto = MANIFIESTO.replace("{version}", numero).replace("{nombre}", &nombre);
    let ico = std::fs::read(ico).expect("no se pudo leer el icono");
    let ruta: Vec<u16> = exe.encode_utf16().chain(once(0)).collect();
    // SAFETY: ruta terminada en cero; los búferes viven hasta que vuelve cada llamada.
    unsafe {
        let h = BeginUpdateResourceW(ruta.as_ptr(), 0);
        assert!(!h.is_null(), "no se pudo abrir {exe}: {}", std::io::Error::last_os_error());
        let pon = |tipo: u16, id: u16, b: &[u8]| {
            let (t, i) = (tipo as usize as *const u16, id as usize as *const u16);
            let ok = UpdateResourceW(h, t, i, 0x0C0A, b.as_ptr().cast(), b.len() as u32);
            assert!(ok != 0, "recurso {tipo}/{id}: {}", std::io::Error::last_os_error());
        };
        // .ico: cabecera de 6 bytes y 16 por imagen; el recurso de grupo usa 14, con el id en vez de la posición.
        let n = u16::from_le_bytes([ico[4], ico[5]]);
        let mut grupo = ico[..6].to_vec();
        for i in 0..n {
            let e = &ico[6 + 16 * i as usize..][..16];
            let u = |k: usize| u32::from_le_bytes(e[k..k + 4].try_into().unwrap()) as usize;
            pon(ICONO, i + 1, &ico[u(12)..][..u(8)]);
            grupo.extend_from_slice(&e[..12]);
            grupo.extend_from_slice(&(i + 1).to_le_bytes());
        }
        pon(GRUPO_ICONO, 1, &grupo);
        pon(MANIFIESTO_TIPO, 1, manifiesto.as_bytes());
        pon(VERSION, 1, &version(&nombre, descripcion, numero));
        assert!(EndUpdateResourceW(h, 0) != 0, "no se pudo guardar: {}", std::io::Error::last_os_error());
    }
    println!("listo: {exe}");
}

fn u16s(s: &str) -> Vec<u8> {
    s.encode_utf16().chain(once(0)).flat_map(u16::to_le_bytes).collect()
}

/// Un bloque de la estructura VS_VERSIONINFO: largo, largo del valor, tipo, clave, valor, hijos.
fn bloque(clave: &str, texto: bool, valor: &[u8], hijos: &[Vec<u8>]) -> Vec<u8> {
    let alinear = |b: &mut Vec<u8>| b.resize(b.len().next_multiple_of(4), 0);
    let largo_valor = if texto { valor.len() / 2 } else { valor.len() };
    let mut b = vec![0, 0];
    b.extend((largo_valor as u16).to_le_bytes());
    b.extend((texto as u16).to_le_bytes());
    b.extend(u16s(clave));
    alinear(&mut b);
    b.extend(valor);
    for h in hijos {
        alinear(&mut b);
        b.extend(h);
    }
    let n = (b.len() as u16).to_le_bytes();
    b[..2].copy_from_slice(&n);
    b
}

fn version(nombre: &str, descripcion: &str, numero: &str) -> Vec<u8> {
    let (mayor, menor) = numero.split_once('.').expect("la versión lleva un punto");
    let parte = |p: &str| p.parse::<u32>().expect("la versión son dos números");
    let ms = parte(mayor) << 16 | parte(menor);
    let archivo = format!("{nombre}.exe");
    let fija: Vec<u8> = [0xFEEF04BD, 0x10000, ms, 0, ms, 0, 0x3F, 0, 0x40004, 1, 0, 0, 0]
        .iter()
        .flat_map(|x: &u32| x.to_le_bytes())
        .collect();
    let textos = [
        ("FileDescription", descripcion),
        ("ProductName", descripcion),
        ("FileVersion", numero),
        ("ProductVersion", numero),
        ("OriginalFilename", archivo.as_str()),
    ];
    let textos: Vec<_> = textos.iter().map(|(k, v)| bloque(k, true, &u16s(v), &[])).collect();
    let tabla = bloque("0c0a04b0", true, &[], &textos);
    let cadenas = bloque("StringFileInfo", true, &[], &[tabla]);
    let idioma = bloque("Translation", false, &[0x0A, 0x0C, 0xB0, 0x04], &[]);
    let variables = bloque("VarFileInfo", true, &[], &[idioma]);
    bloque("VS_VERSION_INFO", false, &fija, &[cadenas, variables])
}
