//! Vista inmutable que dibuja el widget (equivale a `AcctView`, `GroupView` y `View` del C#).

use crate::hora::FechaHora;

/// Herramienta de IA (C#: `Kind`). El número es el de la clave de fila (`"0|correo"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tipo {
    Claude = 0,
    Codex = 1,
    Antigravity = 2,
}

impl Tipo {
    /// Nombre usado en la configuración (`Tipo=` de cada `[Cuenta]`).
    pub fn clave(self) -> &'static str {
        match self {
            Tipo::Claude => "claude",
            Tipo::Codex => "codex",
            Tipo::Antigravity => "antigravity",
        }
    }
}

/// Tokens por tipo (C#: `Tot`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tot {
    /// Entrada nueva (C#: `In`).
    pub entrada: i64,
    /// Caché leída (C#: `CR`).
    pub cache_leida: i64,
    /// Caché escrita (C#: `CW`).
    pub cache_escrita: i64,
    /// Salida (C#: `Out`).
    pub salida: i64,
}

impl Tot {
    /// Suma de los cuatro (C#: `Total`).
    pub fn total(&self) -> i64 {
        self.entrada.wrapping_add(self.cache_leida).wrapping_add(self.cache_escrita).wrapping_add(self.salida)
    }
    /// Suma otro total a este (C#: `Add`).
    pub fn sumar(&mut self, t: &Tot) {
        self.entrada = self.entrada.wrapping_add(t.entrada);
        self.cache_leida = self.cache_leida.wrapping_add(t.cache_leida);
        self.cache_escrita = self.cache_escrita.wrapping_add(t.cache_escrita);
        self.salida = self.salida.wrapping_add(t.salida);
    }
}

/// Límite real del plan que informa Codex (C#: `Limit`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Limite {
    /// Porcentaje usado (C#: `Pct`).
    pub pct: f64,
    /// Duración de la ventana en minutos (C#: `WindowMin`).
    pub ventana_min: i32,
    /// Segundos Unix en que se reinicia (C#: `ResetsAt`).
    pub reinicio: i64,
}

/// Fila de una cuenta (C#: `AcctView`).
#[derive(Clone, Debug, PartialEq)]
pub struct VistaCuenta {
    /// Es la cuenta con la sesión iniciada ahora (C#: `Active`).
    pub activa: bool,
    /// Correo para el inicio de sesión (C#: `Email`); en Claude y Antigravity es el id.
    pub correo: String,
    /// Herramienta (C#: `Kind`).
    pub tipo: Tipo,
    /// Clave única de la fila: `"<tipo>|<id>"` (C#: `Key`).
    pub clave: String,
    /// Nombre que se muestra (C#: `Name`).
    pub nombre: String,
    /// Fila «Sin asignar»: uso que no se pudo atribuir a ninguna cuenta (C#: `Unassigned`).
    pub sin_asignar: bool,
    /// Tokens de hoy (C#: `Today`).
    pub hoy: Tot,
    /// Total de los últimos 7 días, hoy incluido (C#: `D7`).
    pub d7: i64,
    /// Total de todo el historial (`Days` días; C#: `D30`).
    pub d30: i64,
    /// Máximo diario del historial (C#: `Max30`).
    pub max30: i64,
    /// Límite diario configurado, 0 = comparar con el récord (C#: `DailyLimit`).
    pub limite_diario: i64,
    /// Totales de los últimos 14 días; el último es hoy (C#: `Spark`).
    pub spark: [i64; 14],
    /// Tokens de la ventana de 5 h en curso (C#: `Block`).
    pub bloque: i64,
    /// Segundos Unix en que termina la ventana de 5 h en curso; 0 = no hay (C#: `BlockEnd`).
    pub fin_bloque: i64,
    /// Récord de una ventana de 5 h (C#: `Rec5h`).
    pub rec_5h: i64,
    /// Récord de 7 días seguidos (C#: `RecWeek`).
    pub rec_semana: i64,
    /// Límite de 5 h configurado (C#: `Limit5h`).
    pub limite_5h: i64,
    /// Límite semanal configurado (C#: `LimitWeek`).
    pub limite_semana: i64,
    /// Modelo más usado hoy (C#: `TopModel`).
    pub modelo_top: Option<String>,
    /// Límite de 5 h del plan, Codex (C#: `Primary`).
    pub primario: Option<Limite>,
    /// Límite semanal del plan, Codex (C#: `Secondary`).
    pub secundario: Option<Limite>,
    /// Plan, Codex (C#: `Plan`).
    pub plan: Option<String>,
    /// Segundos Unix del último evento (C#: `LastEvent`).
    pub ultimo_evento: i64,
}

impl VistaCuenta {
    pub(crate) fn nueva(tipo: Tipo, clave: String, nombre: String) -> VistaCuenta {
        VistaCuenta {
            activa: false,
            correo: String::new(),
            tipo,
            clave,
            nombre,
            sin_asignar: false,
            hoy: Tot::default(),
            d7: 0,
            d30: 0,
            max30: 0,
            limite_diario: 0,
            spark: [0; 14],
            bloque: 0,
            fin_bloque: 0,
            rec_5h: 0,
            rec_semana: 0,
            limite_5h: 0,
            limite_semana: 0,
            modelo_top: None,
            primario: None,
            secundario: None,
            plan: None,
            ultimo_evento: 0,
        }
    }
}

/// Grupo de una herramienta (C#: `GroupView`).
#[derive(Clone, Debug, PartialEq)]
pub struct VistaGrupo {
    /// C#: `Kind`.
    pub tipo: Tipo,
    /// «Claude Code», «ChatGPT · Codex» o «Antigravity» (C#: `Name`).
    pub nombre: String,
    /// C#: `Rows`.
    pub filas: Vec<VistaCuenta>,
    /// Tokens de hoy del grupo (C#: `Today`).
    pub hoy: i64,
}

/// Vista completa (C#: `View`).
#[derive(Clone, Debug, PartialEq)]
pub struct Vista {
    /// C#: `Groups`.
    pub grupos: Vec<VistaGrupo>,
    /// Hora local en que se construyó (C#: `Updated`).
    pub actualizado: FechaHora,
    /// Lo mismo en segundos Unix.
    pub actualizado_unix: i64,
    /// Tokens de hoy de todo (C#: `Today`).
    pub hoy: i64,
}
