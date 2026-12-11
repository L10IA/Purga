use super::*;
use crate::hora::dias_desde_civil;
use crate::pb::escribir;

fn ctx() -> Ctx {
    Ctx { zona: Zona::utc(), dia_corte: 0, dia_max: i32::MAX }
}

fn prov(t: Tipo) -> Proveedor {
    Proveedor::nuevo(t, "prueba", vec![])
}

fn linea(p: &mut Proveedor, st: &mut EstadoArchivo, c: &mut Ctx, l: &str) {
    procesar_linea(p, st, c, l.as_bytes());
}

fn unix(a: i64, m: u32, d: u32, h: i64) -> i64 {
    dias_desde_civil(a, m, d) * 86_400 + h * 3600
}

fn total_dia(a: &DatosCuenta, dia: i32) -> Tot {
    let mut t = Tot::default();
    for (_, x) in a.dias.get(&dia).into_iter().flatten() {
        t.sumar(x);
    }
    t
}

fn codex(ts: &str, cin: i64, cca: i64, cout: i64) -> String {
    format!(
        r#"{{"timestamp":"{ts}","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":{cin},"cached_input_tokens":{cca},"output_tokens":{cout}}}}},"rate_limits":{{"limit_id":"codex","primary":{{"used_percent":12.5,"window_minutes":300,"resets_at":1797000000}},"plan_type":"plus"}}}}}}"#
    )
}

const META: &str = r#"{"timestamp":"2026-12-10T08:00:00.000Z","type":"session_meta","payload":{"id":"s1","creator_account_id":"cuenta-1"}}"#;
const CONTEXTO: &str = r#"{"timestamp":"2026-12-10T08:00:01.000Z","type":"turn_context","payload":{"model":"gpt-5-codex"}}"#;

#[test]
fn codex_acumulados_con_reinicios() {
    let (mut p, mut st, mut c) = (prov(Tipo::Codex), EstadoArchivo::default(), ctx());
    linea(&mut p, &mut st, &mut c, META);
    linea(&mut p, &mut st, &mut c, CONTEXTO);
    linea(&mut p, &mut st, &mut c, &codex("2026-12-10T08:01:00.000Z", 100, 40, 10));
    linea(&mut p, &mut st, &mut c, &codex("2026-12-10T08:02:00.000Z", 250, 100, 30));
    linea(&mut p, &mut st, &mut c, &codex("2026-12-10T08:02:30.000Z", 250, 100, 30)); // sin cambio: no cuenta
    linea(&mut p, &mut st, &mut c, &codex("2026-12-10T08:03:00.000Z", 50, 0, 5)); // la sesión se reinició
    let a = p.cuentas.get("CUENTA-1").expect("cuenta de la sesión");
    let t = total_dia(a, 20_261_210);
    // entrada nueva = (100-40) + (150-60) + 50; caché leída = 40 + 60; salida = 10 + 20 + 5
    assert_eq!(t, Tot { entrada: 200, cache_leida: 100, cache_escrita: 0, salida: 35 });
    assert_eq!(a.dias[&20_261_210][0].0, "gpt-5-codex");
    assert_eq!(a.primario, Some(Limite { pct: 12.5, ventana_min: 300, reinicio: 1_797_000_000 }));
    assert_eq!(a.plan.as_deref(), Some("plus"));
    assert_eq!(p.vistos.len(), 3);
    assert_eq!(a.ultimo_evento, unix(2026, 12, 10, 8) + 180);

    // Sesión bifurcada: repite los eventos del padre (no cuentan) y añade uno nuevo (sí cuenta).
    let mut hijo = EstadoArchivo::default();
    linea(&mut p, &mut hijo, &mut c, META);
    linea(&mut p, &mut hijo, &mut c, &codex("2026-12-10T08:01:00.000Z", 100, 40, 10));
    linea(&mut p, &mut hijo, &mut c, &codex("2026-12-10T08:02:00.000Z", 250, 100, 30));
    linea(&mut p, &mut hijo, &mut c, &codex("2026-12-10T09:00:00.000Z", 300, 100, 40));
    let t = total_dia(p.cuentas.get("cuenta-1").expect("cuenta"), 20_261_210);
    assert_eq!(t, Tot { entrada: 250, cache_leida: 100, cache_escrita: 0, salida: 45 });
    assert_eq!(hijo.modelo, None);
    assert_eq!(p.cuentas.get("cuenta-1").map(|a| a.dias[&20_261_210].len()), Some(2)); // gpt-5-codex y «codex»
}

#[test]
fn codex_sin_cuenta_y_fuera_de_plazo() {
    let (mut p, mut st, mut c) = (prov(Tipo::Codex), EstadoArchivo::default(), ctx());
    c.dia_corte = 20_261_211;
    linea(&mut p, &mut st, &mut c, &codex("2026-12-10T08:01:00.000Z", 100, 40, 10));
    // la cuenta "" se crea (y se actualizan los límites) aunque el evento quede fuera del plazo
    let a = p.cuentas.get("").expect("cuenta vacía");
    assert!(a.dias.is_empty() && a.primario.is_some());
    assert_eq!((st.l_in, st.l_out), (100, 10));
    assert!(p.vistos.is_empty());
}

fn claude(id: &str, req: &str, ts: &str, modelo: &str, inp: i64, cw: i64, cr: i64, out: i64) -> String {
    format!(
        r#"{{"parentUuid":"x","type":"assistant","message":{{"id":"{id}","type":"message","role":"assistant","model":"{modelo}","usage":{{"input_tokens":{inp},"cache_creation_input_tokens":{cw},"cache_read_input_tokens":{cr},"output_tokens":{out}}}}},"requestId":"{req}","timestamp":"{ts}"}}"#
    )
}

#[test]
fn claude_deduplica_y_asigna_por_hora() {
    let (mut p, mut st, mut c) = (prov(Tipo::Claude), EstadoArchivo::default(), ctx());
    p.registrar_cuenta("a@x.com", 0, unix(2026, 12, 10, 12));
    linea(&mut p, &mut st, &mut c, &claude("m1", "r1", "2026-12-10T10:00:00.000Z", "claude-opus", 1, 2, 3, 4));
    linea(&mut p, &mut st, &mut c, &claude("m1", "r1", "2026-12-10T10:00:00.500Z", "claude-opus", 1, 2, 3, 4)); // repetida
    linea(&mut p, &mut st, &mut c, &claude("m2", "r2", "2026-12-10T13:00:00.000Z", "claude-opus", 10, 0, 0, 1));
    linea(&mut p, &mut st, &mut c, &claude("m3", "r3", "2026-12-10T13:00:00.000Z", "<synthetic>", 10, 0, 0, 1));
    linea(&mut p, &mut st, &mut c, &claude("m4", "r4", "2026-12-10T13:00:00.000Z", "claude-opus", 0, 0, 0, 0));
    assert_eq!(p.vistos.len(), 2);
    let antes = p.cuentas.get("").expect("uso anterior al seguimiento");
    assert_eq!(total_dia(antes, 20_261_210), Tot { entrada: 1, cache_leida: 3, cache_escrita: 2, salida: 4 });
    let despues = p.cuentas.get("A@X.COM").expect("cuenta activa");
    assert_eq!(total_dia(despues, 20_261_210).total(), 11);
}

#[test]
fn linea_de_tiempo_de_cuentas() {
    let mut p = prov(Tipo::Claude);
    assert!(p.registrar_cuenta("a@x.com", 500, 1000)); // primera: desde «ahora», la pista no vale
    assert!(!p.registrar_cuenta("A@x.com", 0, 2000)); // misma cuenta (sin distinguir mayúsculas)
    assert!(p.registrar_cuenta("b@x.com", 2500, 3000)); // pista válida: hora real del cambio
    assert!(p.registrar_cuenta("a@x.com", 100, 4000)); // pista anterior a la última observación: se ignora
    assert_eq!(
        p.linea_tiempo,
        vec![
            Cambio { desde: 1000, cuenta: "a@x.com".into() },
            Cambio { desde: 2500, cuenta: "b@x.com".into() },
            Cambio { desde: 4000, cuenta: "a@x.com".into() },
        ]
    );
    assert_eq!(p.cuenta_en(999), "");
    assert_eq!(p.cuenta_en(1000), "a@x.com");
    assert_eq!(p.cuenta_en(3999), "b@x.com");
    assert_eq!(p.cuenta_en(9999), "a@x.com");
    assert_eq!(p.ultima_obs, 4000);
}

fn temporal(nombre: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("purga-tokens-{}-{nombre}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let _ = std::fs::create_dir_all(&d);
    d
}

#[test]
fn lectura_incremental_de_jsonl() {
    let dir = temporal("jsonl");
    let ruta = dir.join("s.jsonl");
    let l1 = claude("m1", "r1", "2026-12-10T10:00:00.000Z", "claude-opus", 1, 0, 0, 1);
    let largo = format!(r#"{{"type":"assistant","relleno":"{}","message":{{"role":"assistant"}}}}"#, "x".repeat(600));
    let l2 = claude("m2", "r2", "2026-12-10T10:00:01.000Z", "claude-opus", 5, 0, 0, 5);
    // la segunda línea no se cuenta: "role":"assistant" queda después de los primeros 512 bytes
    let contenido = format!("{l1}\r\n{largo}\n{}", &l2[..40]);
    std::fs::write(&ruta, &contenido).expect("escribir");
    let (mut p, mut st, mut c) = (prov(Tipo::Claude), EstadoArchivo::default(), ctx());
    let (mut buf, mut lin) = (vec![0u8; 7], vec![]); // búfer pequeño: las líneas cruzan lecturas
    leer_archivo(&ruta, &mut p, &mut st, &mut c, &mut buf, &mut lin).expect("leer");
    assert_eq!(st.desplazamiento as usize, l1.len() + 2 + largo.len() + 1);
    assert_eq!(p.vistos.len(), 1);
    // se completa la última línea
    std::fs::write(&ruta, format!("{contenido}{}\n", &l2[40..])).expect("escribir");
    leer_archivo(&ruta, &mut p, &mut st, &mut c, &mut buf, &mut lin).expect("leer");
    assert_eq!(p.vistos.len(), 2);
    assert_eq!(total_dia(p.cuentas.get("").expect("cuenta"), 20_261_210).total(), 12);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ventanas_de_5h() {
    let mut a = DatosCuenta::default();
    let t0 = 1_800_000_000 / 60 * 60;
    a.sumar(1, "m", 10, 0, 0, 0, t0);
    a.sumar(1, "m", 20, 0, 0, 0, t0 + 4 * 3600);
    a.sumar(1, "m", 5, 0, 0, 0, t0 + 5 * 3600); // empieza ventana nueva
    a.sumar(1, "m", -5, 0, 0, 0, t0); // imposible: se ignora
    assert_eq!(bloques(&[&a], t0 + 6 * 3600), (5, t0 + 10 * 3600, 30));
    assert_eq!(bloques(&[&a], t0 + 11 * 3600), (0, 0, 30));
    assert_eq!(bloques(&[], 0), (0, 0, 0));
}

#[test]
fn numeros_como_net() {
    assert_eq!(numero_net(19.0), "19");
    assert_eq!(numero_net(12.5), "12.5");
    assert_eq!(numero_net(0.1 + 0.2), "0.3");
    assert_eq!(numero_net(100.0 / 3.0), "33.3333333333333");
    assert_eq!(numero_net(0.0001), "0.0001");
    assert_eq!(numero_net(0.00001), "1E-05");
    assert_eq!(numero_net(1e15), "1E+15");
    assert_eq!(numero_net(123456789012345.0), "123456789012345");
    assert_eq!(numero_net(-2.5), "-2.5");
    assert_eq!(numero_net(0.0), "0");
}

#[test]
fn base64_del_id_token() {
    assert_eq!(base64("eyJlbWFpbCI6ImFAYi5jbyJ9").as_deref(), Some(&br#"{"email":"a@b.co"}"#[..]));
    assert_eq!(base64("YQ==").as_deref(), Some(&b"a"[..]));
    assert!(base64("YQ=").is_none());
    assert!(base64("Y===").is_none());
    assert!(base64("Y$==").is_none());
}

fn cfg_prueba(dir: &Path) -> Config {
    let mut cfg = Config::por_defecto(&dir.join("purga.ini"));
    cfg.dir_claude = dir.join("claude").to_string_lossy().into_owned();
    cfg.dir_codex = dir.join("codex").to_string_lossy().into_owned();
    cfg.dir_gemini = dir.join("gemini").to_string_lossy().into_owned();
    cfg.dir_antigravity_app = dir.join("ag").to_string_lossy().into_owned();
    cfg
}

fn motor_con_datos(dir: &Path) -> Motor {
    let cfg = cfg_prueba(dir);
    let mut m = Motor::con_cache(&cfg, false, true, dir.join("tokens.cache"));
    let (mut c, mut st) = (ctx(), EstadoArchivo::default());
    let ahora = hora::ahora_unix();
    let hoy = Zona::actual().dia(ahora);
    let p = &mut m.proveedores[1];
    linea(p, &mut st, &mut c, META);
    linea(p, &mut st, &mut c, CONTEXTO);
    linea(p, &mut st, &mut c, &codex("2026-12-10T08:01:00.000Z", 100, 40, 10));
    st.desplazamiento = 1234;
    p.archivos.insert("c:\\x\\a.jsonl".into(), st);
    p.correos.insertar("cuenta-1", "yo@x.com".into());
    p.cuenta_activa = Some("cuenta-1".into());
    let q = &mut m.proveedores[0];
    q.registrar_cuenta("a@x.com", 0, 10);
    q.cuenta("").sumar(hoy, "claude-opus", 1, 2, 3, 4, ahora);
    q.cuenta("a@x.com").sumar(hoy, "claude-opus", 10, 0, 0, 0, ahora);
    q.cuenta("a@x.com").sumar(hoy, "claude-haiku", 100, 0, 0, 0, ahora);
    q.vistos.insert(77, hoy);
    m.proveedores[2].modelos.insert(312, "gemini-3-pro".into());
    m
}

#[test]
fn cache_ida_y_vuelta() {
    let dir = temporal("cache");
    let m = motor_con_datos(&dir);
    m.guardar_cache();
    let cfg = cfg_prueba(&dir);
    let r = Motor::con_cache(&cfg, true, true, dir.join("tokens.cache"));
    for (a, b) in m.proveedores.iter().zip(&r.proveedores) {
        assert_eq!(a.archivos, b.archivos);
        assert_eq!(a.cuentas.orden, b.cuentas.orden);
        assert_eq!(a.vistos, b.vistos);
        assert_eq!(a.linea_tiempo, b.linea_tiempo);
        assert_eq!(a.ultima_obs, b.ultima_obs);
        assert_eq!(a.correos.orden, b.correos.orden);
        assert_eq!(a.modelos, b.modelos);
    }
    assert_eq!(m.volcado(), r.volcado());

    // Dañada, truncada, de otra versión o de otra configuración: se descarta sin error.
    let bytes = m.serializar_cache();
    let mut otro = Motor::con_cache(&cfg, false, true, dir.join("x.cache"));
    assert!(!otro.deserializar_cache(&bytes[..bytes.len() - 1]));
    let mut v = bytes.clone();
    v[8] = 99;
    assert!(!otro.deserializar_cache(&v));
    assert!(!otro.deserializar_cache(b"basura"));
    assert!(otro.proveedores.iter().all(|p| p.vistos.is_empty()));
    let mut cfg2 = cfg.clone();
    cfg2.dias = 60;
    let mut otro = Motor::con_cache(&cfg2, false, true, dir.join("x.cache"));
    assert!(!otro.deserializar_cache(&bytes));
    let mut otro = Motor::con_cache(&cfg, false, true, dir.join("x.cache"));
    assert!(otro.deserializar_cache(&bytes));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn vista_y_fusion_de_cuentas() {
    let dir = temporal("vista");
    let _ = std::fs::create_dir_all(dir.join("claude").join("projects"));
    let _ = std::fs::create_dir_all(dir.join("codex").join("sessions"));
    let mut m = motor_con_datos(&dir);
    let mut cfg = cfg_prueba(&dir);
    assert!(fusionar_cuentas(&m.proveedores, &mut cfg));
    assert!(!fusionar_cuentas(&m.proveedores, &mut cfg)); // ya están
    assert_eq!(cfg.cuentas.len(), 2);
    assert_eq!((cfg.cuentas[0].tipo.as_str(), cfg.cuentas[0].nombre.as_str()), ("claude", "a@x.com"));
    assert_eq!((cfg.cuentas[1].tipo.as_str(), cfg.cuentas[1].nombre.as_str(), cfg.cuentas[1].correo.as_str()), ("codex", "yo@x.com", "yo@x.com"));

    let v = m.vista_con(&cfg);
    assert_eq!(v.grupos.len(), 2); // Antigravity no tiene carpeta: no sale
    let claude = &v.grupos[0];
    // Una sola cuenta de Claude: reclama el uso sin asignar.
    assert_eq!(claude.filas.len(), 1);
    let f = &claude.filas[0];
    assert_eq!(f.clave, "0|a@x.com");
    assert_eq!(f.hoy.total(), 120);
    assert_eq!(f.spark[13], 120);
    assert_eq!(f.modelo_top.as_deref(), Some("claude-haiku"));
    assert_eq!(f.correo, "a@x.com");
    let codex = &v.grupos[1].filas[0];
    assert!(codex.activa);
    assert_eq!(codex.correo, "yo@x.com");
    assert_eq!(codex.plan.as_deref(), Some("plus"));

    // Con dos cuentas y ninguna con historial, el uso sin asignar sale aparte.
    cfg.cuentas.push(CuentaCfg { tipo: "claude".into(), id: "b@x.com".into(), ..Default::default() });
    let v = m.vista_con(&cfg);
    let filas = &v.grupos[0].filas;
    assert_eq!(filas.len(), 3);
    assert!(filas[2].sin_asignar && filas[2].nombre == "Sin asignar" && filas[2].hoy.total() == 10);
    assert_eq!(filas[1].nombre, "b@x.com");
    assert_eq!(v.hoy, v.grupos.iter().map(|g| g.hoy).sum::<i64>());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn antigravity_desde_sqlite() {
    let dir = temporal("sqlite");
    let db = dir.join("c.db");
    let mut uso = vec![];
    escribir::entero(&mut uso, 1, 312);
    escribir::entero(&mut uso, 2, 1000);
    escribir::entero(&mut uso, 3, 50);
    escribir::entero(&mut uso, 5, 200);
    escribir::bytes(&mut uso, 7, b"resp-1");
    let mut t = vec![];
    escribir::entero(&mut t, 1, unix(2026, 12, 10, 9) as u64);
    let mut meta = vec![];
    escribir::bytes(&mut meta, 1, &t);
    escribir::bytes(&mut meta, 9, &uso);
    let mut gen = vec![];
    let mut uno = vec![];
    escribir::entero(&mut uno, 3, 312);
    escribir::bytes(&mut uno, 19, b"gemini-3-pro");
    escribir::bytes(&mut gen, 1, &uno);
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02X}")).collect::<String>();
    crate::sqlite::preparar(
        &db,
        &[
            "CREATE TABLE steps (idx INTEGER, metadata BLOB)",
            &format!("INSERT INTO steps VALUES (1, X'{}')", hex(&meta)),
            &format!("INSERT INTO steps VALUES (2, X'{}')", hex(&meta)), // misma respuesta: no cuenta
            "INSERT INTO steps VALUES (3, NULL)",
            "CREATE TABLE gen_metadata (idx INTEGER, data BLOB)",
            &format!("INSERT INTO gen_metadata VALUES (1, X'{}')", hex(&gen)),
        ],
    )
    .expect("preparar la base");
    let (mut p, mut st, mut c) = (prov(Tipo::Antigravity), EstadoArchivo { desplazamiento: -1, ..Default::default() }, ctx());
    assert!(leer_db_antigravity(&mut p, &db, &mut st, &mut c));
    assert_eq!(st.desplazamiento, 3);
    let a = p.cuentas.get("").expect("cuenta");
    assert_eq!(a.dias[&20_261_210], vec![("gemini-3-pro".to_string(), Tot { entrada: 1000, cache_leida: 200, cache_escrita: 0, salida: 50 })]);
    assert_eq!(p.vistos.len(), 1);
    assert!(!leer_db_antigravity(&mut p, &dir.join("no.db"), &mut st, &mut c));
    let _ = std::fs::remove_dir_all(&dir);
}

fn codex_limites(ts: &str, limites: &str) -> String {
    format!(
        r#"{{"timestamp":"{ts}","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":1,"cached_input_tokens":0,"output_tokens":1}}}},"rate_limits":{limites}}}}}"#
    )
}

/// Codex ya no pone siempre la ventana de 5 h en «primary»: en Pro, «primary» es la semanal
/// (10 080 min) y «secondary» viene a null. Cada límite va a su sitio según su ventana.
#[test]
fn codex_limites_por_ventana() {
    let (mut p, mut st, mut c) = (prov(Tipo::Codex), EstadoArchivo::default(), ctx());
    linea(&mut p, &mut st, &mut c, META);
    // Pro: solo semanal, en «primary».
    let pro = r#"{"limit_id":"codex","primary":{"used_percent":22.0,"window_minutes":10080,"resets_at":1797495964},"secondary":null,"plan_type":"pro"}"#;
    linea(&mut p, &mut st, &mut c, &codex_limites("2026-12-10T08:01:00.000Z", pro));
    let a = p.cuentas.get("cuenta-1").expect("cuenta");
    assert_eq!(a.primario, None, "no hay límite de 5 h");
    assert_eq!(a.secundario, Some(Limite { pct: 22.0, ventana_min: 10080, reinicio: 1_797_495_964 }));
    assert_eq!(a.plan.as_deref(), Some("pro"));

    // Evento «premium» sin ventanas: no borra lo anterior.
    let premium = r#"{"limit_id":"premium","primary":null,"secondary":null,"plan_type":"pro"}"#;
    linea(&mut p, &mut st, &mut c, &codex_limites("2026-12-10T08:02:00.000Z", premium));
    let a = p.cuentas.get("cuenta-1").expect("cuenta");
    assert_eq!(a.secundario.map(|l| l.pct), Some(22.0));

    // Plus: 5 h en «primary» y semanal en «secondary» (el formato de siempre).
    let plus = r#"{"limit_id":"codex","primary":{"used_percent":40.0,"window_minutes":300,"resets_at":1797000000},"secondary":{"used_percent":9.0,"window_minutes":10080,"resets_at":1797400000},"plan_type":"plus"}"#;
    linea(&mut p, &mut st, &mut c, &codex_limites("2026-12-10T08:03:00.000Z", plus));
    let a = p.cuentas.get("cuenta-1").expect("cuenta");
    assert_eq!(a.primario.map(|l| (l.pct, l.ventana_min)), Some((40.0, 300)));
    assert_eq!(a.secundario.map(|l| (l.pct, l.ventana_min)), Some((9.0, 10080)));

    // Al revés (semanal en «primary», 5 h en «secondary»): también se ordena.
    let invertido = r#"{"limit_id":"codex","primary":{"used_percent":5.0,"window_minutes":10080,"resets_at":1797400000},"secondary":{"used_percent":70.0,"window_minutes":300,"resets_at":1797000000}}"#;
    linea(&mut p, &mut st, &mut c, &codex_limites("2026-12-10T08:04:00.000Z", invertido));
    let a = p.cuentas.get("cuenta-1").expect("cuenta");
    assert_eq!(a.primario.map(|l| l.pct), Some(70.0));
    assert_eq!(a.secundario.map(|l| l.pct), Some(5.0));
}

/// Los límites del plan de Claude no dicen de qué cuenta son: van a la que tiene la sesión.
#[test]
fn plan_claude_a_la_cuenta_activa() {
    let fila = |n: &str, activa: bool| {
        let mut f = VistaCuenta::nueva(Tipo::Claude, n.into(), n.into());
        f.activa = activa;
        f
    };
    let l = crate::plan_claude::LimitesClaude {
        cinco_h: Some(Limite { pct: 23.5, ventana_min: 300, reinicio: 9 }),
        semana: Some(Limite { pct: 41.0, ventana_min: 10_080, reinicio: 99 }),
        guardado: 1,
    };
    let mut g = VistaGrupo { tipo: Tipo::Claude, nombre: "Claude Code".into(), filas: vec![fila("a", false), fila("b", true)], hoy: 0 };
    aplicar_plan_claude(&mut g, &l);
    assert_eq!(g.filas[0].primario, None);
    assert_eq!(g.filas[1].primario.map(|x| x.pct), Some(23.5));
    assert_eq!(g.filas[1].secundario.map(|x| x.pct), Some(41.0));

    // Dos cuentas y ninguna activa: no se sabe de cuál son.
    let mut g = VistaGrupo { tipo: Tipo::Claude, nombre: "Claude Code".into(), filas: vec![fila("a", false), fila("b", false)], hoy: 0 };
    aplicar_plan_claude(&mut g, &l);
    assert!(g.filas.iter().all(|f| f.primario.is_none()));
}
