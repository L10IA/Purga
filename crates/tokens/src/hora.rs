//! Fechas y hora local. La biblioteca estándar de Rust no conoce las zonas horarias, así que el
//! desfase local de cada instante se pide a Windows (con las reglas de horario de verano de cada año,
//! igual que `DateTime.ToLocalTime` de .NET).

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::Time::{
    GetDynamicTimeZoneInformation, SystemTimeToTzSpecificLocalTimeEx, TzSpecificLocalTimeToSystemTimeEx,
    DYNAMIC_TIME_ZONE_INFORMATION,
};

/// Segundos de un día.
pub const SEG_DIA: i64 = 86_400;
/// Segundos entre el origen de FILETIME (1601-01-01) y el de Unix (1970-01-01).
pub const FT_A_UNIX: i64 = 11_644_473_600;
/// Último segundo que admite `DateTime` de .NET (9999-12-31 23:59:59 UTC).
pub const MAX_SEGUNDOS_NET: i64 = 253_402_300_799;

/// Fecha y hora de reloj (sin zona).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FechaHora {
    pub anio: i32,
    pub mes: u32,
    pub dia: u32,
    pub hora: u32,
    pub minuto: u32,
    pub segundo: u32,
}

impl FechaHora {
    /// Convierte «segundos de reloj desde 1970» (sin zona) en fecha y hora.
    pub fn desde_segundos(s: i64) -> FechaHora {
        let (a, m, d) = civil_desde_dias(s.div_euclid(SEG_DIA));
        let r = s.rem_euclid(SEG_DIA);
        FechaHora {
            anio: a as i32,
            mes: m,
            dia: d,
            hora: (r / 3600) as u32,
            minuto: (r % 3600 / 60) as u32,
            segundo: (r % 60) as u32,
        }
    }
}

/// Segundos Unix actuales (UTC).
pub fn ahora_unix() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64) - 1,
    }
}

/// Días desde 1970-01-01 de una fecha civil (algoritmo de H. Hinnant).
pub fn dias_desde_civil(anio: i64, mes: u32, dia: u32) -> i64 {
    let y = if mes <= 2 { anio - 1 } else { anio };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (mes as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + dia as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Fecha civil (año, mes, día) de un número de días desde 1970-01-01.
pub fn civil_desde_dias(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Días que tiene un mes.
pub fn dias_del_mes(anio: i64, mes: u32) -> u32 {
    match mes {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (anio % 4 == 0 && anio % 100 != 0) || anio % 400 == 0 => 29,
        2 => 28,
        _ => 0,
    }
}

/// Clave de día `aaaammdd` (p. ej. 20261211), como `Engine.DayKey` del C#.
pub fn clave_dia(anio: i64, mes: u32, dia: u32) -> i32 {
    (anio * 10_000 + mes as i64 * 100 + dia as i64) as i32
}

/// Clave de día de un número de días locales desde 1970.
pub fn clave_de_dias(dias: i64) -> i32 {
    let (a, m, d) = civil_desde_dias(dias);
    clave_dia(a, m, d)
}

fn st_desde_segundos(s: i64) -> Option<SYSTEMTIME> {
    let dias = s.div_euclid(SEG_DIA);
    let r = s.rem_euclid(SEG_DIA);
    let (a, m, d) = civil_desde_dias(dias);
    if !(1601..=30827).contains(&a) {
        return None;
    }
    Some(SYSTEMTIME {
        wYear: a as u16,
        wMonth: m as u16,
        wDayOfWeek: (dias + 4).rem_euclid(7) as u16, // 1970-01-01 fue jueves (0 = domingo)
        wDay: d as u16,
        wHour: (r / 3600) as u16,
        wMinute: (r % 3600 / 60) as u16,
        wSecond: (r % 60) as u16,
        wMilliseconds: 0,
    })
}

fn segundos_desde_st(st: &SYSTEMTIME) -> i64 {
    dias_desde_civil(st.wYear as i64, st.wMonth as u32, st.wDay as u32) * SEG_DIA
        + st.wHour as i64 * 3600
        + st.wMinute as i64 * 60
        + st.wSecond as i64
}

/// Zona horaria del sistema, con caché del desfase por tramos de 15 minutos (todos los cambios de
/// horario del mundo caen en múltiplos de 15 minutos UTC).
pub struct Zona {
    tz: Option<DYNAMIC_TIME_ZONE_INFORMATION>,
    cache: HashMap<i64, i64>,
}

impl Zona {
    /// Lee la zona horaria actual de Windows.
    pub fn actual() -> Zona {
        // SAFETY: DYNAMIC_TIME_ZONE_INFORMATION es una estructura de datos simples (todo ceros es válido);
        // la función solo escribe en ella.
        let mut tz: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: puntero válido a una estructura del tamaño esperado.
        let r = unsafe { GetDynamicTimeZoneInformation(&mut tz) };
        Zona { tz: (r != u32::MAX).then_some(tz), cache: HashMap::new() }
    }

    /// Zona fija en UTC (pruebas).
    #[cfg(test)]
    pub fn utc() -> Zona {
        Zona { tz: None, cache: HashMap::new() }
    }

    fn sesgo(&self) -> i64 {
        self.tz.map_or(0, |t| -(t.Bias as i64) * 60)
    }

    /// Segundos que hay que sumar a la hora UTC `unix` para obtener la hora local.
    pub fn desfase(&mut self, unix: i64) -> i64 {
        let tramo = unix.div_euclid(900);
        if let Some(&d) = self.cache.get(&tramo) {
            return d;
        }
        let d = self.calcular(tramo * 900);
        self.cache.insert(tramo, d);
        d
    }

    fn calcular(&self, unix: i64) -> i64 {
        let Some(tz) = &self.tz else { return 0 };
        let Some(utc) = st_desde_segundos(unix) else { return self.sesgo() };
        // SAFETY: SYSTEMTIME es de datos simples.
        let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
        // SAFETY: los tres punteros apuntan a estructuras válidas que viven toda la llamada.
        if unsafe { SystemTimeToTzSpecificLocalTimeEx(tz, &utc, &mut local) } == 0 {
            return self.sesgo();
        }
        segundos_desde_st(&local) - unix
    }

    /// «Segundos de reloj local» del instante UTC `unix`.
    pub fn local(&mut self, unix: i64) -> i64 {
        unix + self.desfase(unix)
    }

    /// Número de día local (días desde 1970) del instante UTC `unix`.
    pub fn dias_locales(&mut self, unix: i64) -> i64 {
        self.local(unix).div_euclid(SEG_DIA)
    }

    /// Clave `aaaammdd` del día local del instante UTC `unix`.
    pub fn dia(&mut self, unix: i64) -> i32 {
        clave_de_dias(self.dias_locales(unix))
    }

    /// Fecha y hora local del instante UTC `unix`.
    pub fn fecha_local(&mut self, unix: i64) -> FechaHora {
        FechaHora::desde_segundos(self.local(unix))
    }

    /// Instante UTC (segundos Unix) de la medianoche local del día `dias_locales`.
    pub fn medianoche_utc(&self, dias_locales: i64) -> i64 {
        let local = dias_locales * SEG_DIA;
        let Some(tz) = &self.tz else { return local };
        let Some(st) = st_desde_segundos(local) else { return local - self.sesgo() };
        // SAFETY: SYSTEMTIME es de datos simples.
        let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
        // SAFETY: los tres punteros apuntan a estructuras válidas que viven toda la llamada.
        if unsafe { TzSpecificLocalTimeToSystemTimeEx(tz, &st, &mut utc) } == 0 {
            return local - self.sesgo();
        }
        segundos_desde_st(&utc)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn civil_ida_y_vuelta() {
        assert_eq!(dias_desde_civil(1970, 1, 1), 0);
        assert_eq!(civil_desde_dias(0), (1970, 1, 1));
        assert_eq!(dias_desde_civil(2000, 3, 1), 11_017);
        for z in -800_000..800_000 {
            if z % 997 != 0 {
                continue;
            }
            let (a, m, d) = civil_desde_dias(z);
            assert!(d >= 1 && d <= dias_del_mes(a, m));
            assert_eq!(dias_desde_civil(a, m, d), z);
        }
    }

    #[test]
    fn claves_de_dia() {
        assert_eq!(clave_dia(2026, 12, 11), 20_261_211);
        let z = dias_desde_civil(2024, 2, 29);
        assert_eq!(clave_de_dias(z), 20_240_229);
        assert_eq!(clave_de_dias(z + 1), 20_240_301);
        assert_eq!(clave_de_dias(dias_desde_civil(2026, 12, 31) + 1), 20_270_101);
        let mut u = Zona::utc();
        assert_eq!(u.dia(0), 19_700_101);
        assert_eq!(u.dia(86_399), 19_700_101);
        assert_eq!(u.dia(86_400), 19_700_102);
        assert_eq!(FechaHora::desde_segundos(3_661).hora, 1);
    }

    #[test]
    fn zona_del_sistema_coherente() {
        let mut z = Zona::actual();
        let ahora = ahora_unix();
        let d = z.desfase(ahora);
        assert!(d.abs() <= 14 * 3600 && d % 900 == 0);
        // La medianoche local de hoy convertida a local vuelve a dar las 00:00 de hoy.
        let hoy = z.dias_locales(ahora);
        let m = z.medianoche_utc(hoy);
        assert_eq!(z.local(m), hoy * SEG_DIA);
        assert!(m <= ahora);
    }
}
