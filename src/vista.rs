//! Lo que dibuja el widget, con independencia de cómo lo calcule el motor de tokens.
//! `desde_motor` es el único sitio que conoce los tipos del crate `tokens`.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tipo {
    Claude,
    Codex,
    Antigravity,
}

#[derive(Clone, Default)]
pub struct Totales {
    pub entrada: i64,
    pub cache_leida: i64,
    pub cache_escrita: i64,
    pub salida: i64,
}
impl Totales {
    pub fn total(&self) -> i64 {
        self.entrada + self.cache_leida + self.cache_escrita + self.salida
    }
}

#[derive(Clone, Default)]
pub struct Limite {
    pub pct: f64,
    /// Unix (s) en que se reinicia; 0 = desconocido.
    pub reinicia: i64,
}

#[derive(Clone)]
pub struct Cuenta {
    pub tipo: Tipo,
    pub clave: String,
    pub nombre: String,
    pub correo: String,
    pub activa: bool,
    pub sin_asignar: bool,
    pub hoy: Totales,
    pub d7: i64,
    pub d30: i64,
    pub chispa: [i64; 14],
    pub bloque: i64,
    pub fin_bloque: i64,
    pub rec_5h: i64,
    pub rec_semana: i64,
    pub limite_5h: i64,
    pub limite_semana: i64,
    pub modelo: String,
    pub primario: Option<Limite>,
    pub secundario: Option<Limite>,
    pub plan: String,
    pub ultimo: i64,
}

#[derive(Clone)]
pub struct Grupo {
    pub tipo: Tipo,
    pub nombre: String,
    pub filas: Vec<Cuenta>,
    pub hoy: i64,
}

#[derive(Clone, Default)]
pub struct Vista {
    pub grupos: Vec<Grupo>,
    pub hoy: i64,
    /// «HH:mm» de la última lectura.
    pub hora: String,
}

/// % de la ventana de 5 h: sobre tu límite si lo configuras, si no sobre tu récord.
pub fn pct_5h(a: &Cuenta) -> f64 {
    let lim = if a.limite_5h > 0 { a.limite_5h } else { a.rec_5h };
    if lim > 0 { 100.0 * a.bloque as f64 / lim as f64 } else { 0.0 }
}

/// % de la semana: sobre tu límite si lo configuras, si no sobre tu récord.
pub fn pct_semana(a: &Cuenta) -> f64 {
    let lim = if a.limite_semana > 0 { a.limite_semana } else { a.rec_semana };
    if lim > 0 { 100.0 * a.d7 as f64 / lim as f64 } else { 0.0 }
}

pub fn desde_motor(v: &tokens::Vista) -> Vista {
    let tipo = |k: tokens::Tipo| match k {
        tokens::Tipo::Claude => Tipo::Claude,
        tokens::Tipo::Codex => Tipo::Codex,
        tokens::Tipo::Antigravity => Tipo::Antigravity,
    };
    let lim = |l: &Option<tokens::Limite>| l.as_ref().map(|l| Limite { pct: l.pct, reinicia: l.reinicio });
    Vista {
        hoy: v.hoy,
        hora: format!("{:02}:{:02}", v.actualizado.hora, v.actualizado.minuto),
        grupos: v
            .grupos
            .iter()
            .map(|g| Grupo {
                tipo: tipo(g.tipo),
                nombre: g.nombre.clone(),
                hoy: g.hoy,
                filas: g
                    .filas
                    .iter()
                    .map(|a| Cuenta {
                        tipo: tipo(a.tipo),
                        clave: a.clave.clone(),
                        nombre: a.nombre.clone(),
                        correo: a.correo.clone(),
                        activa: a.activa,
                        sin_asignar: a.sin_asignar,
                        hoy: Totales {
                            entrada: a.hoy.entrada,
                            cache_leida: a.hoy.cache_leida,
                            cache_escrita: a.hoy.cache_escrita,
                            salida: a.hoy.salida,
                        },
                        d7: a.d7,
                        d30: a.d30,
                        chispa: a.spark,
                        bloque: a.bloque,
                        fin_bloque: a.fin_bloque,
                        rec_5h: a.rec_5h,
                        rec_semana: a.rec_semana,
                        limite_5h: a.limite_5h,
                        limite_semana: a.limite_semana,
                        modelo: a.modelo_top.clone().unwrap_or_default(),
                        primario: lim(&a.primario),
                        secundario: lim(&a.secundario),
                        plan: a.plan.clone().unwrap_or_default(),
                        ultimo: a.ultimo_evento,
                    })
                    .collect(),
            })
            .collect(),
    }
}
