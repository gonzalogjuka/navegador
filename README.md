# Navegador

Navegador liviano para Windows que se achica solo cuando no lo usás. WebView2 (el Chromium que ya trae Windows) + .NET 8 WPF.
Plan, fases y criterios: [`docs/PLAN.md`](docs/PLAN.md).

## Qué tiene
- **Pestañas que se duermen**: una pestaña de fondo pasa a memoria baja y se suspende al minuto; a los 15 min se descarta (queda URL, título, scroll y un **snapshot**: al volver ves la foto al instante mientras la página real carga). Al perder el foco (juego, otra app) se duermen todas las de fondo a los 10 s. Nunca se toca la activa ni la que suena.
- **Presupuesto de RAM** (1 GB por defecto): antes de cargar una página (pestaña nueva, despertar una dormida, ir a otro sitio) hace lugar para lo que va a ocupar, recordando cuánto sumó la última vez ese sitio; si igual se pasa, descarta de una vez las pestañas de fondo usadas hace más tiempo hasta quedar en el 85 % del tope y espera 15 s a que se libere la memoria. Las que usaste en los últimos 3 min (`BudgetKeepRecentMinutes`) van al final. Nunca descarta la activa, la que suena ni las que tienen un formulario que escribiste y no enviaste (lo que completa el sitio, como un buscador, no cuenta).
- **Un proceso por sitio** (`--process-per-site`): pestañas del mismo sitio comparten renderer.
- **Bloqueo de rastreo y publicidad** incluido: prevención de rastreo de Chromium en *Strict* + `blocklist.txt`. Las peticiones normales no pasan por código propio. El escudo de la barra de dirección muestra cuántos se bloquearon en el sitio y lo permite con un clic (naranja = permitido).
- **Arranque liviano**: la sesión se restaura con todas las pestañas dormidas salvo la activa, y la foto de la activa se ve desde el primer instante, antes de que arranque el motor.
- **Fluido** (tomado de cómo lo hace unkernel.dev): Ctrl+T usa un motor de repuesto ya preparado (~45 ms contra ~90; `PrewarmTab`, ~21 MB), nada de destellos blancos en páginas propias, barra de carga y arco en la pestaña que aparecen recién a los 150 ms, pestañas que entran y salen con una animación corta, menús con fundido. Si en Windows están apagados los efectos de animación, la interfaz no se mueve (como `prefers-reduced-motion`).
- **Una sola instancia**: abrirlo otra vez (acceso directo, un link desde otra app, un `.html`) usa la ventana que ya está abierta; `--private` abre ahí una ventana privada. **Navegador predeterminado**: Ajustes → General muestra si Astro lo es y "Hacer predeterminado" lo registra (sin permisos de administrador) y abre Configuración, donde se elige (Windows no deja que un programa se elija solo). También `Navegador.exe --register-default` / `--unregister-default`.
- **Ajustes** (menú ⋮ → Ajustes): ventana por secciones (General, Cuenta y sincronización, Privacidad y seguridad, Rendimiento, Extensiones con un apartado por extensión, IA y apps conectadas, Avanzado). Se guarda al instante; lo que vale al reiniciar lo dice y ofrece "Reiniciar Astro". "Restablecer ajustes" en Avanzado.
- **Cuenta (GitHub)**: favoritos, historial y ajustes viajan a otra PC en un Gist secreto de tu cuenta, **cifrados en la PC** con una frase tuya (AES-256-GCM, PBKDF2 600.000): ni GitHub puede leerlos. Ajustes → Cuenta → "Entrar con GitHub" (código de un solo uso). Sincroniza al abrir, a los 20 s de un cambio, cada 10 min y al cerrar.
- **MCP nativo**: Ajustes → IA y apps conectadas → "Conectar" registra `mcp\navegador-mcp.exe` en Claude Desktop, Claude Code, Cursor u omp. La IA ve y maneja pestañas (abrir, navegar, atrás, recargar, cerrar, leer la página), favoritos, historial y la sincronización; cada permiso se pide una vez y nunca ve las ventanas privadas.
- **Modo reunión con traducción simultánea** (español → inglés, todo local), como extensión: el botón de extensiones (la pieza de rompecabezas de la barra) muestra cada extensión en una fila con un detalle y su interruptor, y la acción para la pestaña ("Traducir esta reunión", recarga la página); las opciones de cada una están en su apartado de Ajustes → Extensiones (prender sola en Meet, Teams web, Zoom web, Whereby y Jitsi, voz natural, intérprete…). En reunión, la píldora "● Reunión" elige qué voz escuchan los demás y el botón de extensiones se pinta de azul. El sitio recibe un micrófono virtual con tu voz traducida; la traduce `voz\astro-voz.exe`, un programa aparte que corre sólo durante la reunión y sólo con el procesador, nunca la placa de video. Empieza a traducir apenas hacés una pausa, sin esperar a confirmar que terminaste la frase. Los modelos (1,2 GB) se bajan la primera vez; mientras tanto, y si algo falla, va tu voz original. También se puede conectar otra app de traducción por la API local.
  - **Intérprete**: Whisper escribe lo que dijiste y un modelo de lenguaje chico y local (Qwen2.5-1.5B) lo dice en inglés por el sentido, mirando lo que se viene hablando, con voz neuronal (Piper). ~1,6 s de demora y ~2,1 GB durante la reunión, medido. Con `"VozInterprete": false` traduce Whisper directo: más literal, ~1,1 s y ~450 MB.
  - **Tus palabras** (en `%LOCALAPPDATA%\Navegador\`): `voz-glosario.txt`, los nombres que usás (productos, empresas, personas, siglas; uno por línea), y `voz-expresiones.txt`, tus modismos y cómo decirlos (`no me cierra = doesn't add up`). Además aprende solo los nombres que se repiten (`voz-aprendido.json`: sólo términos).
  - **La charla**: escucha también a los demás (en tu PC) para tener contexto, y al terminar deja en `voz-reuniones\` las expresiones en inglés que usaron y cómo se dijeron tus modismos. Nunca guarda la conversación ni nada de una ventana privada.
  - Ajustes: `VozEnabled`, `VozInterprete`, `VozEscucha`, `VozExpresiones`, `VozNatural` (false = voz de Windows, ~200 MB menos), `VozAprende`.
- **API local para apps** (fase 6): las apps de tu PC (un traductor, un asistente con un LLM) se conectan por WebSocket con tu permiso: audio del modo reunión, pestañas, favoritos, historial y sincronización. Protocolo y ejemplo: [`docs/API.md`](docs/API.md). Ajustes → IA y apps conectadas → "Olvidar apps".
- Barra de título oscura con las pestañas adentro (como Chrome), el "+" al lado de la última pestaña y minimizar/maximizar/cerrar propios. Sin barra de estado: la RAM real / presupuesto y las pestañas dormidas están arriba del menú ⋮, el zoom y el escudo en la barra de dirección, y la reunión en curso es una píldora junto a extensiones.
- **Controles**: menú ⋮ (nueva pestaña, ventana privada, favoritos, historial, descargas, zoom, buscar, imprimir, borrar datos, ajustes), estrella de favoritos, página de nueva pestaña con buscador, favoritos y recientes, historial (`about:history`), barra de búsqueda en la página, menú de pestaña con clic derecho (recargar, duplicar, dormir ahora, cerrar las demás).
- **Seguridad y privacidad**: HTTPS primero (vuelve a http sólo si el sitio no tiene HTTPS), notificaciones rechazadas, sin canales página→app, contraseñas sin guardar, SmartScreen, candado/advertencia en la barra, borrar datos, ventana privada que no trae nada de la normal (perfil propio, sin favoritos ni historial) y no deja actividad (ni log). Detalle en `docs/PLAN.md`.

Atajos: `Ctrl+T` nueva · `Ctrl+W` cerrar · `Ctrl+Shift+T` reabrir · `Ctrl+Shift+N` ventana privada · `Ctrl+L`/`Alt+D`/`F6` dirección · `Ctrl+D` favorito · `Ctrl+H` historial · `Ctrl+J` descargas · `Ctrl+F` buscar · `Ctrl+P` imprimir · `Ctrl++`/`Ctrl+-`/`Ctrl+0` zoom · `Ctrl+Shift+Supr` borrar datos · `Ctrl+Tab` · `Ctrl+1..9` · `F5` · `Alt+←/→` · `F11` · clic del medio cierra la pestaña.

## Compilar, probar e instalar
```
dotnet test                                   # tests de la lógica (Navegador.Core)
dotnet publish src/Navegador -c Release -o dist
powershell -ExecutionPolicy Bypass -File tools/install-shortcut.ps1   # acceso directo en el escritorio
```
Requiere .NET 8 Desktop Runtime y WebView2 Runtime. Cerrá el navegador antes de publicar. `dotnet publish` también compila el traductor y lo deja en `dist\voz\`.

**Instalador para quien no compila** (`AstroSetup.exe`, ~8 MB, por usuario, sin administrador; baja .NET 8 si falta):
```
powershell -ExecutionPolicy Bypass -File tools/instalador/armar.ps1    # necesita Inno Setup 6: winget install JRSoftware.InnoSetup
powershell -ExecutionPolicy Bypass -File tools/instalador/probar.ps1   # instala en una carpeta de prueba, traduce y desinstala
```

**Prueba del traductor de punta a punta** (oculta, ~50 s; una grabación en español hace de micrófono; mide demora y RAM):
```
powershell -ExecutionPolicy Bypass -File tools/smoke/voz.ps1           # -Carga: con pestañas pesadas · -Url https://meet.jit.si/sala
```

**Si usás MSI Afterburner / RivaTuner (RTSS):** RTSS intercepta DirectX dentro de WebView2 y lo hace caer de vez en cuando. El navegador se recupera solo y lo avisa con una barra naranja arriba de la página. Para que no pase más: `tools/rtss-exclude.ps1` en PowerShell **como administrador** (crea perfiles con `EnableHooking=0` para `msedgewebview2.exe` y `Navegador.exe`) y después `tools/rtss-restart.ps1` (pide permiso y reinicia Afterburner/RTSS, que lee los perfiles al arrancar). `tools/rtss-check.ps1` abre el navegador 8 veces y cuenta las caídas. `RTSSHooks64.dll` sigue apareciendo cargada en todo programa con ventana (hook global); eso es normal.

## Datos y métricas
Todo en `%LOCALAPPDATA%\Navegador`: `settings.json` (menú ⋮ → Ajustes), `session.json`, `data.json` (favoritos e historial), `sync.json` (estado de la cuenta; token y clave protegidos con DPAPI), `WebView2\` (perfil) y `logs\session-*.jsonl`.
El log tiene el formato de `tools/metrics`. Resumen de la última sesión (crea el venv si falta):
```
powershell -NoProfile -ExecutionPolicy Bypass -File tools/stats.ps1
```
A mano:
```
cd tools/metrics && .venv\Scripts\python -m metrics report %LOCALAPPDATA%\Navegador\logs\session-AAAAMMDD-HHMMSS.jsonl
```
Muestras cada 5 s (`app_private_mb`, `renderer_private_mb`, `gpu_private_mb`, `cpu_pct` y `renderer_cpu_pct` —porcentaje de toda la máquina—, `app_procs`, pestañas por estado, bloqueados), spans (`startup`, `suspend_tab`, `discard_tab`, `restore_tab`), eventos `make_room` (lugar hecho antes de cargar), `budget_discard` (`reason` budget o room), `discard_skipped` (formulario sin enviar), `instance_request`, e intervalos `focus_lost→hibernate_done` y `focus_gained→tab_active_ready`.
No uses `metrics record --app msedgewebview2` para medir el navegador: ese nombre lo comparten otras apps.

Opciones: `Navegador.exe [--data-dir <carpeta>] [--private] [--automation <pasos.txt>] [url | archivo.html]` y `--register-default` / `--unregister-default`.
- `--data-dir`: otra carpeta de datos (pruebas, sin tocar tu perfil). Cada carpeta de datos es una instancia aparte.
- `--automation`: prueba de humo **oculta**: las ventanas se abren fuera de la pantalla, sin barra de tareas y sin tomar el foco; los menús no se abren (se dibujan en la captura); la app se cierra sola al terminar, aunque falle. El navegador ejecuta los pasos internamente (también arrancando con `--private`) y guarda capturas en `<datos>\shots\`. Pasos listos en `tools/smoke/` (`controles.txt`, `privacidad.txt`, `privada.txt`, `snapshot*.txt`, `formulario.txt`, `cpu-suspendida.txt`, `uso-real.txt`, `alternar-pesadas.txt`; el modo reunión con `reunion.ps1`). Modo reunión: `meeting on|off`, `meetingvoice auto|original|translated|both`, `translator tone|off`, `meetingstate`, `msgprobe`. Órdenes: `wait MS`, `go TEXTO`, `newtab [TEXTO]`, `tab N`, `sleep N`, `bookmark`, `find TEXTO`, `findclose`, `zoom +|-|0`, `history`, `menu`, `extensions` (panel de extensiones), `tabmenu N`, `closemenus`, `private`, `main`, `toprivate`, `js CÓDIGO`, `type TEXTO` (escribe en el campo enfocado con eventos de entrada reales), `cleardata`, `shot NOMBRE`, `close`. Las ventanas privadas no escriben en el log; sólo quedan los pasos y los resultados de `js` de la prueba. Nunca usar teclas o clics simulados sobre el escritorio real.
- Rastros de la ventana privada: `powershell -ExecutionPolicy Bypass -File tools/smoke/privada-rastros.ps1` (4 corridas ocultas; busca en toda la carpeta de datos; termina en `RESULTADO: OK` o `FALLA`).

## Estructura
| Carpeta | Qué |
|---|---|
| `src/Navegador.Core` | Lógica pura: política de hibernación, lista de bloqueo, barra de direcciones, HTTPS primero, favoritos/historial, páginas propias, ajustes, sesión, log |
| `src/Navegador` | App WPF + WebView2 |
| `src/Astro.Voz` | Traductor de voz (`astro-voz.exe`): Whisper nativo, detector de voz, traducción por adelantado, intérprete (modelo de lenguaje local), voz neuronal (Piper) o de Windows. Programa aparte; habla con Astro por un named pipe |
| `tools/instalador` | Instalador `AstroSetup.exe` (Inno Setup): `armar.ps1`, `probar.ps1`, `astro.iss` |
| `tests/Navegador.Tests` | xUnit de `Navegador.Core` |
| `tools/metrics` | Medidor en Python (sampler, reportes, benchmarks) |
| `tools/*.ps1` | Ícono, acceso directo, estadísticas (`stats.ps1`) y RivaTuner (`rtss-*.ps1`) |
