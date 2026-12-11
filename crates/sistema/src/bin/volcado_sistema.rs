//! Verificación: imprime el resumen del sistema y los 15 procesos con más RAM y con más memoria gráfica.
//! Uso: `cargo run -p sistema --bin volcado_sistema`

use sistema::{filas, Monitor};

fn mb(b: u64) -> String {
    format!("{:>9.1} MB", b as f64 / 1_048_576.0)
}

fn main() {
    let mut m = Monitor::nuevo();
    m.refrescar();
    std::thread::sleep(std::time::Duration::from_millis(1000));
    let t = std::time::Instant::now();
    m.refrescar();
    let coste = t.elapsed();

    let r = m.resumen();
    println!("== Resumen (refresco en {:.1} ms)", coste.as_secs_f64() * 1000.0);
    println!("RAM usada   {} de {}", mb(r.ram_usada), mb(r.ram_total));
    println!("CPU         {:.1} %", r.cpu_pct);
    println!("Procesos    {}", r.num_procesos);
    println!("GPU por proceso disponible: {}", m.gpu_disponible());
    for (i, g) in r.gpus.iter().enumerate() {
        println!(
            "GPU {}: {} · dedicada {} de {} · compartida {} de {} · uso {:.1} %",
            i + 1,
            g.nombre,
            mb(g.ded_usada),
            mb(g.ded_total),
            mb(g.comp_usada),
            mb(g.comp_total),
            g.uso_pct
        );
    }
    println!("RAM de este programa: {}", mb(m.ram_propia()));

    let mut v: Vec<_> = m.procesos().cloned().collect();
    v.sort_by(|a, b| b.ram_privada.cmp(&a.ram_privada));
    println!("\n== 15 procesos con más RAM (privada / conjunto de trabajo total)");
    for p in v.iter().take(15) {
        println!(
            "{:>7} {:<28} {} {}  CPU {:>5.1} %{}",
            p.pid,
            trunc(&p.nombre, 28),
            mb(p.ram_privada),
            mb(p.conjunto),
            p.cpu,
            if p.protegido { "  [protegido]" } else { "" }
        );
    }
    v.sort_by(|a, b| b.gpu_ded.cmp(&a.gpu_ded));
    println!("\n== 15 procesos con más memoria gráfica dedicada (dedicada / compartida / uso)");
    for p in v.iter().filter(|p| p.gpu_ded > 0).take(15) {
        println!("{:>7} {:<28} {} {}  {:>5.1} %", p.pid, trunc(&p.nombre, 28), mb(p.gpu_ded), mb(p.gpu_comp), p.gpu_uso);
    }

    let d = Default::default();
    let o = filas::Opciones { gpu: false, agrupar: true, consulta: "", columna: filas::Columna::Ram, desc: true, desplegadas: &d };
    println!("\n== 8 apps con más RAM (agrupadas)");
    for f in filas::construir(m.procesos(), &o).iter().take(8) {
        println!("{:>4}× {:<34} {}", f.cantidad, trunc(&f.visible, 34), mb(f.ram));
    }
    let suma: u64 = m.procesos().map(|p| p.ram_privada).sum();
    println!("\nSuma de RAM privada de todos los procesos: {}", mb(suma));
}

fn trunc(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}
