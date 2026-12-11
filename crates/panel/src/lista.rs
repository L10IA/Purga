//! Lista de procesos dibujada a mano: solo pinta las filas visibles. Encabezados con orden,
//! apps desplegables, selección múltiple, barra de desplazamiento propia y teclado.

use std::collections::HashSet;

use dibujo::{bytes, icono_de_archivo, mezclar, tema, Alin, Color, Fuentes, Lienzo, Rect};
use sistema::filas::{Columna, Fila};
use sistema::formato::pct;
use sistema::Monitor;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

/// Anchos fijos (a 100 %) de las columnas 1–6; la 0 (nombre) se queda con el resto.
const ANCHOS: [f32; 7] = [0.0, 84.0, 62.0, 150.0, 150.0, 98.0, 56.0];

const FLECHA_ABAJO: &str = "\u{E70D}";
const FLECHA_ARRIBA: &str = "\u{E70E}";
const FLECHA_DER: &str = "\u{E76C}";
const CANDADO: &str = "\u{E72E}";

/// Lo que la lista pide al panel tras un evento.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Evento {
    Nada,
    Redibujar,
    Seleccion,
    Orden,
    Despliegue,
    Finalizar,
    /// Menú contextual en este punto (coordenadas de la ventana).
    Menu(i32, i32),
}

pub(crate) struct Lista {
    pub filas: Vec<Fila>,
    pub sel: HashSet<String>,
    pub desplegadas: HashSet<String>,
    pub col: Columna,
    pub desc: bool,
    pub gpu: bool,
    pub agrupada: bool,
    pub vacio_titulo: String,
    pub vacio_sub: String,
    /// Posición en la ventana.
    pub r: Rect,
    pub esc: f32,
    ancla: Option<String>,
    scroll: i32,
    hover: Option<usize>,
    hover_cab: Option<usize>,
    arrastre: Option<(i32, i32)>,
    thumb: Rect,
    thumb_hover: bool,
    cx: [i32; 7],
    cw: [i32; 7],
}

impl Lista {
    pub fn nueva(agrupada: bool) -> Self {
        Lista {
            filas: Vec::new(),
            sel: HashSet::new(),
            desplegadas: HashSet::new(),
            col: Columna::Ram,
            desc: true,
            gpu: false,
            agrupada,
            vacio_titulo: "Sin resultados".into(),
            vacio_sub: String::new(),
            r: Rect::default(),
            esc: 1.0,
            ancla: None,
            scroll: 0,
            hover: None,
            hover_cab: None,
            arrastre: None,
            thumb: Rect::default(),
            thumb_hover: false,
            cx: [0; 7],
            cw: [0; 7],
        }
    }

    fn s(&self, v: f32) -> i32 {
        (v * self.esc).round() as i32
    }
    fn fila_h(&self) -> i32 {
        self.s(40.0)
    }
    fn cab_h(&self) -> i32 {
        self.s(40.0)
    }
    /// Zona de las filas, en coordenadas de la lista.
    fn cuerpo(&self) -> Rect {
        Rect::new(1, self.cab_h(), (self.r.w - 2).max(0), (self.r.h - self.cab_h() - self.s(6.0)).max(0))
    }
    fn contenido_h(&self) -> i32 {
        self.filas.len() as i32 * self.fila_h() + self.s(8.0)
    }
    fn max_scroll(&self) -> i32 {
        (self.contenido_h() - self.cuerpo().h).max(0)
    }
    fn acento(&self) -> Color {
        if self.gpu {
            tema::GPU
        } else {
            tema::RAM
        }
    }

    fn limitar_scroll(&mut self) {
        self.scroll = self.scroll.clamp(0, self.max_scroll());
    }

    pub fn arriba_del_todo(&mut self) {
        self.scroll = 0;
    }

    /// Cambia las filas conservando la selección que siga existiendo. Devuelve si la selección cambió.
    /// `raton`: posición del ratón en coordenadas de la ventana, si está dentro.
    pub fn poner_filas(&mut self, filas: Vec<Fila>, raton: Option<(i32, i32)>) -> bool {
        self.filas = filas;
        let antes = self.sel.len();
        let vivas: HashSet<&str> = self.filas.iter().map(|f| f.clave.as_str()).collect();
        self.sel.retain(|k| vivas.contains(k.as_str()));
        self.limitar_scroll();
        self.hover = raton.filter(|&(x, y)| self.r.contiene(x, y)).and_then(|(_, y)| self.fila_en(y - self.r.y));
        self.sel.len() != antes
    }

    pub fn seleccionadas(&self) -> Vec<&Fila> {
        self.filas.iter().filter(|f| self.sel.contains(&f.clave)).collect()
    }

    pub fn limpiar_seleccion(&mut self) {
        self.sel.clear();
    }

    /// Añade la fila `i` a la selección y la deja como ancla (para `panel::simular`).
    pub fn seleccionar(&mut self, i: usize) -> Evento {
        let Some(k) = self.filas.get(i).map(|f| f.clave.clone()) else { return Evento::Nada };
        self.sel.insert(k.clone());
        self.ancla = Some(k);
        Evento::Seleccion
    }

    fn fila_en(&self, y: i32) -> Option<usize> {
        let b = self.cuerpo();
        if y < b.y || y >= b.abajo() {
            return None;
        }
        let rel = y - b.y - self.s(4.0) + self.scroll;
        if rel < 0 {
            return None;
        }
        let i = (rel / self.fila_h()) as usize;
        (i < self.filas.len()).then_some(i)
    }

    fn indice(&self, clave: Option<&str>) -> Option<usize> {
        let k = clave?;
        self.filas.iter().position(|f| f.clave == k)
    }

    fn columnas(&mut self) {
        let hueco = self.s(14.0);
        let (izq, der) = (self.s(16.0), self.r.w - self.s(24.0));
        let fijo: i32 = (1..7).map(|i| self.s(ANCHOS[i]) + hueco).sum();
        self.cx[0] = izq;
        self.cw[0] = self.s(150.0).max(der - izq - fijo);
        let mut x = izq + self.cw[0] + hueco;
        for i in 1..7 {
            self.cx[i] = x;
            self.cw[i] = self.s(ANCHOS[i]);
            x += self.cw[i] + hueco;
        }
    }

    fn cabecera_en(&self, x: i32) -> Option<usize> {
        (0..7).find(|&i| x >= self.cx[i] - self.s(6.0) && x < self.cx[i] + self.cw[i] + self.s(6.0))
    }

    fn titulo(&self, i: usize) -> &'static str {
        match i {
            0 => "PROCESO",
            1 if self.agrupada => "CANT. / PID",
            1 => "PID",
            2 => "CPU",
            3 => "RAM",
            4 => "VRAM",
            5 => "COMPARTIDA",
            _ => "GPU",
        }
    }

    /// ¿Está el ratón (coordenadas de la ventana) sobre un encabezado? (para la mano)
    pub fn sobre_cabecera(&self, x: i32, y: i32) -> bool {
        self.r.contiene(x, y) && y - self.r.y < self.cab_h() && self.cabecera_en(x - self.r.x).is_some()
    }

    // ------------------------------------------------------------------ pintado

    pub fn pintar(&mut self, l: &mut Lienzo, f: &Fuentes, mut mon: Option<&mut Monitor>) {
        self.columnas();
        let (ox, oy, w, h) = (self.r.x, self.r.y, self.r.w, self.r.h);
        if w <= 0 || h <= 0 {
            return;
        }
        let s = |v: f32| (v * self.esc).round() as i32;
        l.redondo(self.r, s(14.0) as f32, tema::SUPERFICIE);
        l.borde_redondo(self.r, s(14.0) as f32, tema::BORDE, 1.0);

        // Encabezados
        let cab = self.cab_h();
        for i in 0..7 {
            let activa = self.col as usize == i;
            let c = if activa {
                tema::TEXTO
            } else if self.hover_cab == Some(i) {
                tema::TEXTO_TENUE
            } else {
                tema::TEXTO_DEBIL
            };
            let al = if i == 0 { Alin::IZQ } else { Alin::DER };
            let t = self.titulo(i);
            let hr = Rect::new(ox + self.cx[i], oy, self.cw[i], cab);
            if activa {
                let flecha = if self.desc { FLECHA_ABAJO } else { FLECHA_ARRIBA };
                let tw = l.medir(t, f.etiqueta);
                let aw = s(14.0);
                let fx = if i == 0 { ox + self.cx[i] + tw + s(4.0) } else { ox + self.cx[i] + self.cw[i] - tw - aw - s(2.0) };
                l.texto(flecha, f.glifo_peq, Rect::new(fx, oy, aw, cab), self.acento(), Alin::MEDIO);
            }
            l.texto(t, f.etiqueta, hr, c, al | Alin::MEDIO);
        }
        l.rect(Rect::new(ox + s(12.0), oy + cab - 1, w - s(24.0), 1), tema::BORDE);

        let cuerpo = self.cuerpo();
        let cuerpo_abs = Rect::new(ox + cuerpo.x, oy + cuerpo.y, cuerpo.w, cuerpo.h);
        let max_ram = self.filas.iter().map(|f| f.ram).max().unwrap_or(1).max(1);
        let max_gpu = self.filas.iter().map(|f| f.gpu_ded).max().unwrap_or(1).max(1);

        l.recortar(cuerpo_abs);
        if !self.filas.is_empty() {
            let fh = self.fila_h();
            let arriba = cuerpo.y + s(4.0);
            let primera = (self.scroll / fh).max(0) as usize;
            let ultima = (((self.scroll + cuerpo.h) / fh + 1) as usize).min(self.filas.len() - 1);
            for i in primera..=ultima {
                let y = oy + arriba + i as i32 * fh - self.scroll;
                self.pintar_fila(l, f, mon.as_deref_mut(), i, y, max_ram, max_gpu);
            }
        } else {
            let t1 = Rect::new(ox, oy + cuerpo.y + cuerpo.h / 2 - s(30.0), w, s(26.0));
            l.texto(&self.vacio_titulo, f.cuerpo_semi, t1, tema::TEXTO_TENUE, Alin::CENTRO | Alin::MEDIO);
            l.texto(&self.vacio_sub, f.pequena, Rect::new(ox, t1.abajo(), w, s(22.0)), tema::TEXTO_DEBIL, Alin::CENTRO | Alin::MEDIO);
        }
        l.quitar_recorte();

        // Barra de desplazamiento
        self.thumb = Rect::default();
        let max = self.max_scroll();
        if max > 0 {
            let vista = cuerpo.h - s(8.0);
            let th = s(30.0).max((vista as f32 * (cuerpo.h as f32 / self.contenido_h() as f32)) as i32);
            let pista = vista - th;
            let ty = cuerpo.y + s(4.0) + (pista as f32 * (self.scroll as f32 / max as f32)) as i32;
            let activa = self.thumb_hover || self.arrastre.is_some();
            let tw = if activa { s(7.0) } else { s(4.0) };
            self.thumb = Rect::new(w - s(11.0), ty, s(8.0), th);
            let bx = ox + w - s(7.0) - tw / 2;
            l.redondo(Rect::new(bx, oy + ty, tw, th), tw as f32 / 2.0, if activa { tema::TEXTO_DEBIL } else { tema::BORDE });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn pintar_fila(&self, l: &mut Lienzo, f: &Fuentes, mon: Option<&mut Monitor>, i: usize, y: i32, max_ram: u64, max_gpu: u64) {
        let s = |v: f32| (v * self.esc).round() as i32;
        let ox = self.r.x;
        let r = &self.filas[i];
        let fh = self.fila_h();
        let sel = self.sel.contains(&r.clave);
        let acc = self.acento();
        let rr = Rect::new(ox + s(6.0), y + 1, self.r.w - s(26.0), fh - 2);
        let fondo_sel = mezclar(tema::SUPERFICIE, acc, 0.13);
        if sel {
            l.redondo(rr, s(9.0) as f32, fondo_sel);
            l.redondo(Rect::new(rr.x + s(1.0), y + s(11.0), s(3.0), fh - s(22.0)), s(2.0) as f32, acc);
        } else if self.hover == Some(i) {
            l.redondo(rr, s(9.0) as f32, tema::SUPERFICIE2);
        }
        let fondo = if sel {
            fondo_sel
        } else if self.hover == Some(i) {
            tema::SUPERFICIE2
        } else {
            tema::SUPERFICIE
        };
        let principal = if r.protegido { tema::TEXTO_TENUE } else { tema::TEXTO };
        let (cx, cw) = (self.cx.map(|v| v + ox), self.cw);

        // Flecha para desplegar / guía de las hijas
        let mut nx = cx[0];
        if self.agrupada {
            if r.hija {
                let ultima = i + 1 >= self.filas.len() || !self.filas[i + 1].hija;
                let g = (self.esc.round() as i32).max(1);
                let gx = nx + s(9.0);
                let medio = y + fh / 2;
                let fin = if ultima { medio } else { y + fh };
                l.rect(Rect::new(gx, y - 1, g, fin - y + 1), tema::BORDE);
                l.rect(Rect::new(gx, medio, s(10.0), g), tema::BORDE);
                nx += s(28.0);
            } else {
                if r.desplegable {
                    let (glifo, c) = if r.desplegada { (FLECHA_ABAJO, acc) } else { (FLECHA_DER, tema::TEXTO_TENUE) };
                    l.texto(glifo, f.glifo_peq, Rect::new(nx, y, s(18.0), fh), c, Alin::CENTRO | Alin::MEDIO);
                }
                nx += s(24.0);
            }
        }

        // Icono y nombre
        let tam = if r.hija { s(16.0) } else { s(20.0) };
        let ir = Rect::new(nx, y + (fh - tam) / 2, tam, tam);
        let ic = r.ruta.as_deref().map(icono_de_archivo).unwrap_or(std::ptr::null_mut());
        if !ic.is_null() {
            l.icono(ic, ir.x, ir.y, tam);
        } else {
            l.redondo(ir, s(5.0) as f32, tema::BORDE);
            let letra: String = r.visible.chars().next().map_or("?".into(), |c| c.to_uppercase().collect());
            l.texto(&letra, f.etiqueta, ir, tema::TEXTO_TENUE, Alin::CENTRO | Alin::MEDIO);
        }
        let tx = ir.derecha() + s(10.0);
        let candado = if r.protegido { s(22.0) } else { 0 };
        let disp = cx[0] + cw[0] - tx - candado;
        let mut secundario = r.secundario.clone();
        if let (Some(pid), Some(m)) = (r.proceso, mon) {
            if r.hija || !self.agrupada {
                if let Some(a) = m.args(pid).filter(|a| !a.is_empty()) {
                    secundario = Some(a.to_string()); // distingue instancias: «renderer», el script de node…
                }
            }
        }
        let letra = if r.hija { f.cuerpo } else { f.cuerpo_semi };
        let pw = l.medir(&r.visible, letra);
        l.texto(&r.visible, letra, Rect::new(tx, y, (pw + 2).min(disp), fh), if r.hija { tema::TEXTO_TENUE } else { principal }, Alin::MEDIO);
        if let Some(sec) = secundario.filter(|_| pw + s(40.0) < disp) {
            l.texto(&sec, f.pequena, Rect::new(tx + pw + s(8.0), y + 1, disp - pw - s(8.0), fh), tema::TEXTO_DEBIL, Alin::MEDIO);
        }
        if r.protegido {
            l.texto(CANDADO, f.glifo_peq, Rect::new(cx[0] + cw[0] - s(16.0), y, s(16.0), fh), tema::TEXTO_DEBIL, Alin::MEDIO);
        }

        // Instancias / PID
        if self.agrupada && !r.hija {
            let t = format!("×{}", r.cantidad);
            let pw = l.medir(&t, f.pequena) + s(14.0);
            let pastilla = Rect::new(cx[1] + cw[1] - pw, y + (fh - s(20.0)) / 2, pw, s(20.0));
            let varios = r.cantidad > 1;
            l.redondo(pastilla, s(10.0) as f32, if varios { mezclar(fondo, tema::TEXTO, 0.08) } else { fondo });
            l.texto(&t, f.pequena, pastilla, if varios { tema::TEXTO_TENUE } else { tema::TEXTO_DEBIL }, Alin::CENTRO | Alin::MEDIO);
        } else {
            l.texto(&r.pid.to_string(), f.pequena, Rect::new(cx[1], y, cw[1], fh), tema::TEXTO_TENUE, Alin::DER | Alin::MEDIO);
        }

        // CPU
        let (t, c) = if r.cpu < 0.05 { ("0 %".to_string(), tema::TEXTO_DEBIL) } else { (pct(r.cpu), tema::TEXTO) };
        l.texto(&t, f.cuerpo, Rect::new(cx[2], y, cw[2], fh), c, Alin::DER | Alin::MEDIO);

        // RAM y VRAM con barra
        self.celda_barra(l, f, cx[3], cw[3], y, r.ram, max_ram, tema::RAM, !self.gpu, fondo);
        self.celda_barra(l, f, cx[4], cw[4], y, r.gpu_ded, max_gpu, tema::GPU, self.gpu, fondo);

        // Compartida
        let (t, c) = if r.gpu_comp > 0 { (bytes(r.gpu_comp), tema::TEXTO_TENUE) } else { ("—".to_string(), tema::TEXTO_DEBIL) };
        l.texto(&t, f.cuerpo, Rect::new(cx[5], y, cw[5], fh), c, Alin::DER | Alin::MEDIO);

        // GPU %
        let (t, c) = if r.gpu_uso < 0.05 { ("—".to_string(), tema::TEXTO_DEBIL) } else { (pct(r.gpu_uso), tema::TEXTO) };
        l.texto(&t, f.cuerpo, Rect::new(cx[6], y, cw[6], fh), c, Alin::DER | Alin::MEDIO);
    }

    #[allow(clippy::too_many_arguments)]
    fn celda_barra(&self, l: &mut Lienzo, f: &Fuentes, x: i32, ancho: i32, y: i32, v: u64, max: u64, acc: Color, activa: bool, fondo: Color) {
        let s = |v: f32| (v * self.esc).round() as i32;
        let fh = self.fila_h();
        let valor_w = s(70.0);
        let t = if v > 0 { bytes(v) } else { "—".to_string() };
        let c = if v == 0 {
            tema::TEXTO_DEBIL
        } else if activa {
            tema::TEXTO
        } else {
            tema::TEXTO_TENUE
        };
        l.texto(&t, if activa { f.cuerpo_semi } else { f.cuerpo }, Rect::new(x + ancho - valor_w, y, valor_w, fh), c, Alin::DER | Alin::MEDIO);
        let bw = ancho - valor_w - s(10.0);
        if bw < s(12.0) {
            return;
        }
        let bh = s(4.0);
        let pista = Rect::new(x, y + (fh - bh) / 2, bw, bh);
        l.redondo(pista, bh as f32 / 2.0, mezclar(fondo, tema::TEXTO, 0.07));
        if v > 0 {
            // Raíz cuadrada: deja ver también los procesos pequeños.
            let ancho_v = ((bw as f64 * (v as f64 / max as f64).sqrt()) as i32).max(bh);
            l.redondo(Rect::new(pista.x, pista.y, ancho_v, bh), bh as f32 / 2.0, if activa { acc } else { mezclar(fondo, acc, 0.45) });
        }
    }

    // ------------------------------------------------------------------ ratón (coordenadas de la ventana)

    pub fn mover(&mut self, x: i32, y: i32) -> Evento {
        let (x, y) = (x - self.r.x, y - self.r.y);
        if let Some((y0, s0)) = self.arrastre {
            let vista = self.cuerpo().h - self.s(8.0);
            let pista = (vista - self.thumb.h).max(1);
            self.scroll = s0 + ((y - y0) as f32 * (self.max_scroll() as f32 / pista as f32)) as i32;
            self.limitar_scroll();
            return Evento::Redibujar;
        }
        let th = self.thumb.contiene(x, y);
        let hc = if y >= 0 && y < self.cab_h() { self.cabecera_en(x) } else { None };
        let h = if th || x < 0 || x >= self.r.w { None } else { self.fila_en(y) };
        if h != self.hover || hc != self.hover_cab || th != self.thumb_hover {
            self.hover = h;
            self.hover_cab = hc;
            self.thumb_hover = th;
            return Evento::Redibujar;
        }
        Evento::Nada
    }

    pub fn salir(&mut self) -> Evento {
        if self.hover.is_some() || self.hover_cab.is_some() || self.thumb_hover {
            self.hover = None;
            self.hover_cab = None;
            self.thumb_hover = false;
            return Evento::Redibujar;
        }
        Evento::Nada
    }

    /// Devuelve si empezó a arrastrar la barra (para capturar el ratón).
    pub fn arrastrando(&self) -> bool {
        self.arrastre.is_some()
    }

    pub fn abajo(&mut self, x: i32, y: i32, derecho: bool, ctrl: bool, mayus: bool) -> Evento {
        let (lx, ly) = (x - self.r.x, y - self.r.y);
        if !derecho && self.thumb.contiene(lx, ly) {
            self.arrastre = Some((ly, self.scroll));
            return Evento::Redibujar;
        }
        if ly < self.cab_h() {
            if let (Some(c), false) = (self.cabecera_en(lx), derecho) {
                if self.col as usize == c {
                    self.desc = !self.desc;
                } else {
                    self.col = Columna::TODAS[c];
                    self.desc = c != 0;
                }
                return Evento::Orden;
            }
            return Evento::Nada;
        }
        let Some(i) = self.fila_en(ly) else {
            if !derecho && !self.sel.is_empty() {
                self.sel.clear();
                self.ancla = None;
                return Evento::Seleccion;
            }
            return Evento::Nada;
        };
        let clave = self.filas[i].clave.clone();
        if !derecho && self.en_flecha(i, lx) {
            return self.alternar(i);
        }
        if derecho {
            if !self.sel.contains(&clave) {
                self.sel.clear();
                self.sel.insert(clave.clone());
                self.ancla = Some(clave);
            }
            return Evento::Menu(x, y);
        }
        if ctrl {
            if !self.sel.remove(&clave) {
                self.sel.insert(clave.clone());
            }
            self.ancla = Some(clave);
        } else if let (true, Some(a)) = (mayus, self.indice(self.ancla.as_deref())) {
            self.sel.clear();
            for k in a.min(i)..=a.max(i) {
                self.sel.insert(self.filas[k].clave.clone());
            }
        } else {
            self.sel.clear();
            self.sel.insert(clave.clone());
            self.ancla = Some(clave);
        }
        Evento::Seleccion
    }

    pub fn soltar(&mut self) -> Evento {
        if self.arrastre.take().is_some() {
            return Evento::Redibujar;
        }
        Evento::Nada
    }

    /// Segundo clic de un doble clic (el primero ya pasó por `abajo`).
    pub fn doble(&mut self, x: i32, y: i32) -> Evento {
        let (lx, ly) = (x - self.r.x, y - self.r.y);
        match self.fila_en(ly) {
            Some(i) if ly >= self.cab_h() && !self.en_flecha(i, lx) => self.alternar(i),
            _ => Evento::Nada,
        }
    }

    pub fn rueda(&mut self, delta: i32, x: i32, y: i32) -> Evento {
        self.scroll -= delta * self.fila_h() * 3 / 120;
        self.limitar_scroll();
        self.hover = if self.r.contiene(x, y) { self.fila_en(y - self.r.y) } else { None };
        Evento::Redibujar
    }

    fn en_flecha(&self, i: usize, x: i32) -> bool {
        let r = &self.filas[i];
        self.agrupada && !r.hija && r.desplegable && x >= self.cx[0] - self.s(6.0) && x < self.cx[0] + self.s(22.0)
    }

    /// Despliega o pliega la app de la fila `i`.
    pub fn alternar(&mut self, i: usize) -> Evento {
        let Some(r) = self.filas.get(i) else { return Evento::Nada };
        if r.hija || !r.desplegable {
            return Evento::Nada;
        }
        if !self.desplegadas.remove(&r.clave) {
            self.desplegadas.insert(r.clave.clone());
        }
        Evento::Despliegue
    }

    pub fn alternar_clave(&mut self, clave: &str) -> Evento {
        match self.indice(Some(clave)) {
            Some(i) => self.alternar(i),
            None => Evento::Nada,
        }
    }

    // ------------------------------------------------------------------ teclado

    pub fn tecla(&mut self, vk: u16, ctrl: bool) -> Evento {
        let fh = self.fila_h();
        let pagina = (self.cuerpo().h / fh - 1).max(1) as i64;
        let actual = self.indice(self.ancla.as_deref()).map_or(-1, |i| i as i64);
        let n = self.filas.len() as i64;
        let destino: Option<i64> = match vk {
            VK_UP => Some(if actual < 0 { 0 } else { actual - 1 }),
            VK_DOWN => Some(if actual < 0 { 0 } else { actual + 1 }),
            VK_PRIOR => Some(actual - pagina),
            VK_NEXT => Some(if actual < 0 { pagina } else { actual + pagina }),
            VK_HOME => Some(0),
            VK_END => Some(n - 1),
            VK_DELETE => return Evento::Finalizar,
            VK_RETURN => {
                return if actual >= 0 { self.alternar(actual as usize) } else { Evento::Nada };
            }
            VK_RIGHT => {
                if actual >= 0 {
                    let r = &self.filas[actual as usize];
                    if !r.hija && r.desplegable && !r.desplegada {
                        return self.alternar(actual as usize);
                    }
                }
                return Evento::Nada;
            }
            VK_LEFT => {
                if actual < 0 {
                    return Evento::Nada;
                }
                let r = &self.filas[actual as usize];
                if r.desplegada {
                    return self.alternar(actual as usize);
                }
                if r.hija {
                    self.indice(r.grupo.as_deref()).map(|i| i as i64)
                } else {
                    None
                }
            }
            VK_ESCAPE => {
                if !self.sel.is_empty() {
                    self.sel.clear();
                    self.ancla = None;
                    return Evento::Seleccion;
                }
                return Evento::Nada;
            }
            0x41 if ctrl => {
                for r in &self.filas {
                    self.sel.insert(r.clave.clone());
                }
                return Evento::Seleccion;
            }
            _ => None,
        };
        match destino {
            Some(d) if n > 0 => {
                let d = d.clamp(0, n - 1) as usize;
                let k = self.filas[d].clave.clone();
                self.sel.clear();
                self.sel.insert(k.clone());
                self.ancla = Some(k);
                self.asegurar_visible(d);
                Evento::Seleccion
            }
            _ => Evento::Nada,
        }
    }

    /// Punto (en la ventana) para abrir el menú con el teclado: debajo de la fila activa.
    pub fn punto_menu(&self) -> Option<(i32, i32)> {
        let i = self.indice(self.ancla.as_deref())?;
        let y = self.cuerpo().y + self.s(4.0) + i as i32 * self.fila_h() - self.scroll + self.fila_h();
        Some((self.r.x + self.cx[0] + self.s(40.0), self.r.y + y.clamp(self.cab_h(), self.r.h)))
    }

    fn asegurar_visible(&mut self, i: usize) {
        let arriba = i as i32 * self.fila_h();
        let vista = self.cuerpo().h - self.s(8.0);
        if arriba < self.scroll {
            self.scroll = arriba;
        } else if arriba + self.fila_h() > self.scroll + vista {
            self.scroll = arriba + self.fila_h() - vista;
        }
        self.limitar_scroll();
    }
}
