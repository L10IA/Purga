//! Campo de texto de una línea (la búsqueda): texto, cursor y selección, sin nada de ventanas.

#[derive(Default, Debug, Clone)]
pub(crate) struct CampoTexto {
    car: Vec<char>,
    /// Posición del cursor, en caracteres.
    pub cursor: usize,
    /// Otro extremo de la selección (si hay).
    ancla: Option<usize>,
}

impl CampoTexto {
    pub fn texto(&self) -> String {
        self.car.iter().collect()
    }

    pub fn vacio(&self) -> bool {
        self.car.is_empty()
    }

    pub fn largo(&self) -> usize {
        self.car.len()
    }

    /// Los primeros `n` caracteres (para medir dónde va el cursor).
    pub fn prefijo(&self, n: usize) -> String {
        self.car[..n.min(self.car.len())].iter().collect()
    }

    /// Selección como (inicio, fin), si no está vacía.
    pub fn seleccion(&self) -> Option<(usize, usize)> {
        let a = self.ancla?;
        (a != self.cursor).then(|| (a.min(self.cursor), a.max(self.cursor)))
    }

    pub fn seleccionado(&self) -> String {
        self.seleccion().map_or(String::new(), |(a, b)| self.car[a..b].iter().collect())
    }

    pub fn seleccionar_todo(&mut self) {
        self.ancla = Some(0);
        self.cursor = self.car.len();
    }

    /// Borra todo. Devuelve si cambió el texto.
    pub fn limpiar(&mut self) -> bool {
        let habia = !self.car.is_empty();
        self.car.clear();
        self.cursor = 0;
        self.ancla = None;
        habia
    }

    fn quitar_seleccion(&mut self) -> bool {
        match self.seleccion() {
            Some((a, b)) => {
                self.car.drain(a..b);
                self.cursor = a;
                self.ancla = None;
                true
            }
            None => {
                self.ancla = None;
                false
            }
        }
    }

    /// Escribe (sustituye la selección). Los saltos de línea y caracteres de control se ignoran.
    pub fn insertar(&mut self, s: &str) -> bool {
        let nuevos: Vec<char> = s.chars().filter(|c| !c.is_control()).collect();
        let quitado = self.quitar_seleccion();
        if nuevos.is_empty() {
            return quitado;
        }
        let n = nuevos.len();
        self.car.splice(self.cursor..self.cursor, nuevos);
        self.cursor += n;
        true
    }

    fn salto(&self, desde: usize, atras: bool) -> usize {
        let mut i = desde;
        if atras {
            while i > 0 && self.car[i - 1].is_whitespace() {
                i -= 1;
            }
            while i > 0 && !self.car[i - 1].is_whitespace() {
                i -= 1;
            }
        } else {
            let n = self.car.len();
            while i < n && !self.car[i].is_whitespace() {
                i += 1;
            }
            while i < n && self.car[i].is_whitespace() {
                i += 1;
            }
        }
        i
    }

    /// Retroceso (`atras`) o Supr; con `palabra`, la palabra entera (Ctrl).
    pub fn borrar(&mut self, atras: bool, palabra: bool) -> bool {
        if self.quitar_seleccion() {
            return true;
        }
        let (a, b) = if atras {
            if self.cursor == 0 {
                return false;
            }
            (if palabra { self.salto(self.cursor, true) } else { self.cursor - 1 }, self.cursor)
        } else {
            if self.cursor >= self.car.len() {
                return false;
            }
            (self.cursor, if palabra { self.salto(self.cursor, false) } else { self.cursor + 1 })
        };
        self.car.drain(a..b);
        self.cursor = a;
        true
    }

    /// Lleva el cursor a `pos`; con `extender` (Mayús) amplía la selección.
    pub fn mover(&mut self, pos: usize, extender: bool) {
        let pos = pos.min(self.car.len());
        if extender {
            if self.ancla.is_none() {
                self.ancla = Some(self.cursor);
            }
        } else {
            self.ancla = None;
        }
        self.cursor = pos;
    }

    pub fn izquierda(&mut self, extender: bool, palabra: bool) {
        if !extender {
            if let Some((a, _)) = self.seleccion() {
                self.mover(a, false);
                return;
            }
        }
        let p = if palabra { self.salto(self.cursor, true) } else { self.cursor.saturating_sub(1) };
        self.mover(p, extender);
    }

    pub fn derecha(&mut self, extender: bool, palabra: bool) {
        if !extender {
            if let Some((_, b)) = self.seleccion() {
                self.mover(b, false);
                return;
            }
        }
        let p = if palabra { self.salto(self.cursor, false) } else { self.cursor + 1 };
        self.mover(p, extender);
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn campo(s: &str) -> CampoTexto {
        let mut c = CampoTexto::default();
        c.insertar(s);
        c
    }

    #[test]
    fn escribir_y_borrar() {
        let mut c = campo("chrme");
        c.izquierda(false, false);
        c.izquierda(false, false);
        assert!(c.insertar("o"));
        assert_eq!(c.texto(), "chrome");
        assert!(c.borrar(true, false));
        assert_eq!(c.texto(), "chrme");
        c.mover(99, false);
        assert!(!c.borrar(false, false));
        assert!(c.borrar(true, false));
        assert_eq!(c.texto(), "chrm");
        assert!(!c.insertar("\r\n"));
    }

    #[test]
    fn seleccion_y_sustitucion() {
        let mut c = campo("node server");
        c.seleccionar_todo();
        assert_eq!(c.seleccionado(), "node server");
        c.insertar("ñ");
        assert_eq!(c.texto(), "ñ");
        let mut c = campo("abc def");
        c.mover(0, false);
        c.derecha(true, true);
        assert_eq!(c.seleccionado(), "abc ");
        c.derecha(false, false);
        assert_eq!(c.cursor, 4);
    }

    #[test]
    fn palabras_con_ctrl() {
        let mut c = campo("uno dos  tres");
        assert!(c.borrar(true, true));
        assert_eq!(c.texto(), "uno dos  ");
        c.mover(0, false);
        assert!(c.borrar(false, true));
        assert_eq!(c.texto(), "dos  ");
        assert!(c.limpiar());
        assert!(!c.limpiar());
    }
}
