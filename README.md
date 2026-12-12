<img src="docs/icon.png" width="96" align="right" alt="">

# Purga

**Un widget de escritorio para Windows que te enseña de un vistazo cuánta RAM, memoria gráfica y CPU usas, y cuántos tokens gasta cada una de tus cuentas de IA: Claude Code, ChatGPT/Codex y Antigravity.**
Un clic abre un panel para ver qué procesos ocupan la memoria y cerrar los que sobran.
Escrito en Rust, sin dependencias aparte de las API de Windows: un ejecutable de menos de 1 MB que usa unos 25 MB de RAM. Sin red salvo una opción: los créditos de ElevenLabs, si añades tu clave.

[English below](#english)

> Purga reúne en un solo programa a **Tokenmeter** (el contador de tokens, antes en C#, que vivía en este mismo repositorio) y a la antigua Purga (el panel de procesos).

<p>
<img src="docs/screenshot.png" width="340" alt="Widget de Purga">
<img src="docs/screenshot-ficha.png" width="340" alt="Widget con la ficha de una cuenta desplegada">
</p>

*Capturas con cuentas de demostración (`Purga.exe --captura x.png --demo`).*

## El widget

- **Sistema:** RAM, memoria gráfica (de la GPU con más memoria dedicada) y CPU, cada una con su anillo, su historial reciente y el número de procesos. Un clic en esta tarjeta abre el panel de procesos.
- **Tokens:** una fila por cuenta, agrupadas por herramienta. Un clic despliega la ficha de la cuenta: tokens de hoy, 7 y 30 días, entrada y salida, caché, barras de 14 días y modelo principal.
  - **ChatGPT · Codex:** el % **real** de los límites de 5 horas y semanal de tu plan, con lo que falta para el reinicio (sale de los `rate_limits` del propio Codex). Cada límite se coloca por la duración de su ventana: en los planes que solo tienen límite semanal, el de 5 h sale como «–».
  - **Claude Code:** el % **real** de los límites de 5 horas y semanal de tu plan si activas la barra de estado de Purga (ver [% real de Claude](#-real-de-claude-opcional)). Si no, los tokens de tu ventana de 5 horas y de los últimos 7 días, como % del límite que configures o de tu récord.
  - **Antigravity:** los tokens de tu **ventana de 5 horas** actual y de los últimos 7 días, como % del límite que configures o, si no pones ninguno, de tu récord.
  - La cifra grande de cada cuenta es el uso de **hoy** y vuelve a 0 a medianoche.
  - **ElevenLabs (opcional):** créditos usados del periodo de tu plan, su % y cuándo se reinician. Ver [ElevenLabs](#elevenlabs-opcional).
- La cabecera muestra el total de hoy de todas las cuentas.
- Arrastra el widget para moverlo. Clic derecho: abrir panel, actualizar tokens, qué mostrar, números exactos, siempre encima, iniciar con Windows, configurar cuentas y salir.
- Abrir `Purga.exe` cuando ya está en marcha abre el panel en la misma copia, así que el acceso directo del menú Inicio sirve de botón «abrir panel».

## El panel de procesos

- Tarjetas de RAM, memoria gráfica (si hay dos GPU, un botón cambia entre ellas) y sistema.
- Lista ordenable por CPU, RAM, memoria gráfica dedicada y compartida, y uso de GPU. Agrupa por aplicación (despliega el grupo para ver cada proceso) y busca por nombre o PID.
- Selecciona uno o varios procesos (Ctrl+clic) y pulsa **Finalizar** o la tecla Supr: el botón pide confirmación antes de cerrar nada.
- Clic derecho: finalizar el proceso, todas las instancias o también sus subprocesos, abrir la ubicación del archivo, y copiar la ruta, el PID o la línea de comandos.
- **Ejecutar como administrador** vuelve a abrir Purga con permisos para ver y cerrar procesos de otros usuarios y del sistema.
- Refresco cada 1, 2 o 5 segundos.

**Protecciones al finalizar.** Purga nunca cierra procesos críticos de Windows ni a sí misma. Antes de cerrar un proceso comprueba que su PID no se haya reutilizado (compara la hora de creación), y al finalizar con subprocesos no baja por `explorer.exe`.

## Cuentas

Purga detecta tus cuentas y las añade a `purga.ini`. Cambia su `Nombre` para reconocerlas:

```ini
[Cuenta]
Tipo=codex                 ; claude | codex | antigravity
Id=0a1b2c3d-…              ; correo (Claude, Antigravity) o id de cuenta (Codex). No lo cambies.
Nombre=ChatGPT trabajo
Oculta=no                  ; si = no mostrar esta cuenta
Historial=no               ; si = darle a esta cuenta el uso de antes de empezar a seguirlas
Limite5h=0                 ; tokens por 5 h de tu plan (0 = comparar con tu récord)
LimiteSemanal=0            ; tokens por semana de tu plan (0 = comparar con tu récord)
```

Cómo se reparte el uso cuando tienes varias cuentas en la misma aplicación:

- **Codex** guarda la cuenta en cada sesión, así que el reparto es exacto, historial incluido. Cada cuenta tiene además sus propios límites de plan.
- **Claude Code** y **Antigravity** no la guardan. Purga anota qué cuenta tiene la sesión iniciada (`~/.claude.json` y `app_storage.json` de Antigravity) y asigna cada mensaje por su hora. Funciona desde que Purga empieza a seguir las cuentas, así que conviene activar *Iniciar con Windows*. El uso anterior aparece como *Sin asignar*, salvo que tengas una sola cuenta o pongas `Historial=si` en una.

Clic derecho → *Configurar cuentas…* abre el archivo y aplica los cambios al cerrarlo.

**Iniciar sesión y cambiar de cuenta.** La cuenta con la sesión iniciada en cada herramienta aparece como **● activa**. Pasa el ratón por otra cuenta y pulsa **Iniciar sesión**, o usa **+ cuenta** junto al nombre de la herramienta:

| Herramienta | Qué abre el botón |
|---|---|
| Claude Code | `claude.exe auth login --email=<esa cuenta>` (con el correo ya puesto) |
| ChatGPT · Codex | `codex.exe login` |
| Antigravity | la aplicación, donde cambias de cuenta desde tu perfil |

Terminas en la página del servicio, en tu navegador, y Purga detecta la nueva cuenta activa en unos segundos. Purga nunca ve tu contraseña ni tus tokens: lanza el programa oficial directamente, sin shell, con argumentos fijos y el correo validado, y no lee su salida.

**¿Vienes de Tokenmeter?** El formato del archivo es el mismo: copia tu `tokenmeter.ini` junto a `Purga.exe` con el nombre `purga.ini`.

## Por qué los tokens son exactos

- **Claude Code** (`~/.claude/projects/**/*.jsonl`, subagentes incluidos): Claude Code escribe varias líneas por mensaje con el mismo `message.id` + `requestId`, y cada mensaje se cuenta una sola vez.
- **Codex** (`~/.codex/sessions`, `archived_sessions`): los eventos `token_count` llevan el total acumulado de la sesión y Purga suma la diferencia con el anterior. Las sesiones bifurcadas que repiten los eventos de su sesión madre se detectan y se saltan.
- **Antigravity** (`~/.gemini/antigravity*/conversations/*.db`): cada paso del modelo guarda su uso, su hora y su id de respuesta. Purga lo lee en solo lectura con el `winsqlite3.dll` que trae Windows.
- **Ventanas de 5 horas:** empiezan con el primer mensaje tras terminar la anterior y duran 5 horas, como las de los planes.
- Los días usan tu zona horaria. Se admiten rutas de más de 260 caracteres.

El motor de tokens se comparó con la versión anterior (Tokenmeter en C#, verificada a su vez contra un script independiente en Python): los totales por cuenta, día y modelo coinciden token a token.

## Ligero

- Lectura incremental: cada archivo se lee una vez y después solo lo nuevo. El estado se guarda en `%LOCALAPPDATA%\Purga\tokens.cache`, así que los arranques siguientes tardan menos de un segundo.
- El monitor del sistema reutiliza sus búferes y tarda unos 10–16 ms por lectura.
- Pintado con GDI+ y doble búfer, con escalado por monitor (DPI).

## % real de Claude (opcional)

Claude Code no guarda en disco el % que llevas gastado de tu plan: solo se lo pasa a su barra de estado (el campo `rate_limits`, para planes Pro, Max y Ultra). `purga-linea.exe` hace de barra de estado: guarda esos dos porcentajes y sus horas de reinicio en `%USERPROFILE%\.claude\purga\limites.txt` y Purga los muestra en la cuenta de Claude con la sesión iniciada.

1. Si ya tenías una barra de estado, copia su comando tal cual en `%USERPROFILE%\.claude\purga\linea-original.txt`. `purga-linea` le pasará la misma entrada, así que tu barra se seguirá viendo igual. Si no tenías, no hace falta: mostrará «Claude Code».
2. En `%USERPROFILE%\.claude\settings.json` pon:

```json
"statusLine": { "type": "command", "command": "\"C:\\ruta\\a\\Purga\\purga-linea.exe\"" }
```

El dato llega con la primera respuesta de cada sesión de Claude Code. El archivo va en la carpeta de Claude y no en AppData porque la app de escritorio de Claude aísla lo que se escribe en AppData.

## ElevenLabs (opcional)

ElevenLabs no guarda en tu equipo lo que llevas gastado, así que es lo único que Purga consulta por internet, y solo si lo activas:

1. En ElevenLabs, crea una clave de API con permiso solo de **leer el usuario** (`user_read`) y cópiala.
2. Clic derecho en el widget → **Añadir ElevenLabs**. Purga toma la clave del portapapeles, la guarda en el **Administrador de credenciales de Windows** (nunca en `purga.ini`) y vacía el portapapeles.

Cada 15 minutos pide `GET https://api.elevenlabs.io/v1/user/subscription` por HTTPS (WinHTTP, con la validación de certificados de Windows) y muestra plan, créditos usados, total y reinicio. La clave solo se envía a `api.elevenlabs.io`. Para quitarla: clic derecho → **ElevenLabs: quitar la clave**.

## Compilar y usar

Necesitas Windows 10/11 y [Rust](https://rustup.rs) (toolchain MSVC o GNU).

```powershell
powershell -ExecutionPolicy Bypass -File compilar.ps1
.\Purga.exe
```

`compilar.ps1` pasa las pruebas, compila en modo release, añade el icono y el manifiesto (con `src/bin/empaquetar.rs`) y deja `Purga.exe` y `purga-linea.exe` en la carpeta; léelo antes de ejecutarlo. `-ExecutionPolicy Bypass` afecta solo a ese comando. Si solo quieres compilar: `cargo build --release`.

## Configuración (`purga.ini`, junto al exe)

| Clave | Por defecto | Qué hace |
|---|---|---|
| `ClaudeDir` / `CodexDir` / `GeminiDir` | `%USERPROFILE%\.claude` / `.codex` / `.gemini` | Carpetas de datos (respeta `CLAUDE_CONFIG_DIR` y `CODEX_HOME`) |
| `AntigravityAppDir` | `%APPDATA%\Antigravity` | Dónde guarda Antigravity la cuenta con sesión iniciada |
| `ClaudeExe` / `CodexExe` / `AntigravityExe` | (automático) | Programas que abre **Iniciar sesión**: un `.exe` local con ese nombre exacto |
| `Days` | `30` | Días de historial (7–365) |
| `RefreshSeconds` | `30` | Segundos entre lecturas de tokens |
| `IntervaloSistema` | `2000` | Milisegundos entre lecturas de RAM, gráfica y CPU: `1000`, `2000` o `5000` |
| `ShowClaude` / `ShowCodex` / `ShowAntigravity` / `MostrarSistema` | `true` | Mostrar u ocultar cada sección |
| `TopMost`, `Exact`, `Opacity`, `X`, `Y` | | Opciones de la ventana |

## Línea de órdenes

```powershell
Purga.exe --captura widget.png [--demo] [--expandir]   # pinta el widget en un PNG y sale
```

## Limitaciones

- La interfaz está solo en español.
- Antigravity no guarda su % de límite del plan, así que su medidor compara con tu récord o con el límite que configures. Claude tampoco, salvo con la barra de estado de Purga.
- La barra de estado de Claude no dice de qué cuenta son los límites: Purga los pone en la cuenta con la sesión iniciada.
- Grok y otras aplicaciones de chat no están: no guardan los tokens en tu equipo.

## Privacidad

Purga solo lee archivos locales y no abre ninguna conexión de red, salvo la consulta a `api.elevenlabs.io` si añades una clave de ElevenLabs. `purga-linea` no usa la red: solo guarda dos porcentajes y sus horas de reinicio. De las herramientas de IA lee recuentos de tokens, nombres de modelo, horas y porcentajes de límite. Para distinguir cuentas lee solo el correo o el id de la cuenta con sesión iniciada. Nunca lee ni guarda contraseñas, tokens de acceso, prompts ni respuestas. Más detalle en [SECURITY.md](SECURITY.md).

---

## English

**A Windows desktop widget that shows your RAM, GPU memory and CPU at a glance, plus how many tokens each of your AI accounts uses: Claude Code, ChatGPT/Codex and Antigravity.** One click opens a process panel to see what is using memory and close what you don't need. Written in Rust with no dependencies beyond the Windows APIs: one executable under 1 MB, about 25 MB of RAM. No network, except an optional ElevenLabs credits check if you add your API key. The interface is in Spanish.

Purga merges **Tokenmeter** (the token counter, formerly in C#, that lived in this repository) with the old Purga process panel.

- **Widget:** system card (RAM, GPU memory, CPU) and one row per AI account. Codex rows show the real % of your plan's 5-hour and weekly limits (placed by window length). Claude Code rows show the real % too if you set `purga-linea.exe` as Claude Code's status line (it saves `rate_limits` to `%USERPROFILE%\.claude\purga\limites.txt` and passes its input on to the command in `linea-original.txt` there); otherwise, like Antigravity, they show your current 5-hour window and last 7 days against the limit you set or your own record. The big number is today's usage. Click a row for details; click the system card to open the process panel. Right-click for the menu.
- **ElevenLabs (optional):** right-click → *Añadir ElevenLabs* takes an API key (the `user_read` permission is enough) from the clipboard, stores it in Windows Credential Manager and clears the clipboard. Every 15 minutes Purga calls `GET https://api.elevenlabs.io/v1/user/subscription` over HTTPS and shows the plan's credits used, total and reset date. This is Purga's only network access.
- **Process panel:** sortable by CPU, RAM, dedicated/shared GPU memory and GPU use; grouped by app; search by name or PID; end one or several processes after a confirmation. It never ends critical Windows processes or itself, checks that a PID has not been reused before ending it, and does not walk into `explorer.exe` when ending a process tree.
- **Accounts:** detected automatically and stored in `purga.ini` (same format as `tokenmeter.ini`; copy it over if you used Tokenmeter). The **Sign in** button starts the official sign-in (`claude auth login`, `codex login`, or the Antigravity app) directly, without a shell, with fixed arguments and a validated e-mail; Purga never sees your password or tokens.
- **Accuracy:** each Claude message is counted once, Codex totals are taken from running `token_count` deltas with forked sessions skipped, and Antigravity usage is read read-only from its SQLite files. Totals match the previous C# version token for token.

Build: install [Rust](https://rustup.rs), then run `powershell -ExecutionPolicy Bypass -File compilar.ps1` (tests, release build, icon) and start `Purga.exe`. Capture the widget to a PNG with `Purga.exe --captura widget.png --demo`.

## Seguridad / Security

Ver [SECURITY.md](SECURITY.md): qué lee y escribe Purga y cómo informar de una vulnerabilidad.
See [SECURITY.md](SECURITY.md) for what Purga reads and writes, and how to report a vulnerability.

## Licencia / License

MIT. Ver / see [LICENSE](LICENSE).
