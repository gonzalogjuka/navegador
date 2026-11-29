# Paso de Astro a Rust: dónde quedó

## Decisión
- Gonzalo eligió (28/11) **pasar todo a Rust por etapas**, hasta igualar todas las funciones. La versión C# (0.9.3)
  sigue siendo la instalada hasta que la de Rust la iguale.
- **El traductor (Astro.Voz, 1.847 líneas) queda afuera**: sigue en C#; el navegador en Rust tendría que lanzar
  `astro-voz.exe` y hablar su protocolo de pipe (`src/Navegador.Core/Voz/VozProtocol.cs`).
- Medición previa, mostrada a Gonzalo antes de decidir (Astro 0.9.3 abierto): Navegador.exe (código C#) 75 MB privados
  (12 %) y 11,5 s de procesador; WebView2 (8 procesos) 566 MB (88 %) y 10,6 s. Rust puede bajar la parte propia
  (estimado 15–25 MB, arranque sin JIT); el motor WebView2 es el mismo en los dos.
- A pasar: 9.268 líneas (interfaz WPF 5.189, lógica `Navegador.Core` 1.979, MCP 253).

## Hecho
1. **Rust instalado** (usuario, sin administrador): rustup 1.100.1 con host `x86_64-pc-windows-gnu`, perfil minimal,
   en `%USERPROFILE%\.cargo` y `%USERPROFILE%\.rustup`. No se agregó al PATH del sistema (`--no-modify-path`).
   No hay Visual Studio ni Build Tools en la PC, por eso la cadena GNU.
2. **llvm-mingw 20261117** (ucrt x86_64) descomprimido en `D:\Tools\llvm-mingw` (zip en `D:\Tools\_downloads`).
   Se usa sólo su `llvm-dlltool.exe`: el `dlltool` de GNU que trae rustup falla con `CreateProcess` porque busca un
   ensamblador (`as`) que no viene.
3. **Workspace** en `rust/`: `Cargo.toml` (miembros `astro-core` y `astro`, edición 2024, perfil release con LTO),
   `rust/.cargo/config.toml` (`-C dlltool=D:/Tools/llvm-mingw/bin/llvm-dlltool.exe`).
   - `astro-core`: módulo `sync` (ver punto 4) y `version()`.
   - `astro`: **spike** en `src/main.rs`: ventana Win32 + una vista WebView2 (crates `windows` 0.61 y
     `webview2-com` 0.39) que navega a una URL. Sirve para confirmar que la cadena compila y enlaza y para medir la
     memoria propia.
4. **Sincronización con la cuenta de GitHub en `astro-core::sync`** (29/11, para la 0.10.0), compatible con la versión
   C# (`src/Navegador.Core/Sync`): las dos leen y escriben el mismo `astro-sync.json` del mismo Gist secreto.
   - `crypto`: AES-256-GCM, clave PBKDF2-HMAC-SHA256 de la frase (600.000 vueltas, salt de 16 bytes que crea el primer
     dispositivo), nonce nuevo en cada escritura, AAD `astro-sync/1`. Sólo crates RustCrypto puros (`aes-gcm`,
     `pbkdf2`, `sha2`) + `base64` + `getrandom`: nada de C, compila con la cadena GNU.
   - `payload`: el texto plano en camelCase (favoritos, lápidas, historial, `historyClearedUtc`, ajustes como objeto
     JSON opaco con claves de C# en PascalCase y en su orden, `serde_json` con `preserve_order`). `dates`: fechas como
     el formato "o" de .NET (fracción hasta 7 dígitos sin ceros finales, `Z`).
   - `merge`: función pura con las mismas reglas que `SyncMerge.Merge` de C# (URL normalizadas con el crate `url`;
     favoritos con lápidas de 90 días; historial por máximos, recorte a 2000 y borrado que no vuelve; ajustes por el
     `settingsUpdatedUtc` más nuevo; tipo apagado = queda lo remoto). `same_content` compara como conjuntos (sin
     fecha, PC ni orden): si lo mezclado no cambia lo de la cuenta, `sync_once` no sube nada. Al portar los favoritos,
     cambiar el título de uno existente tiene que poner su `addedUtc` en ahora, como en C#.
   - `github`: trait `GitHub` (Device Flow con scope `gist`, buscar/crear/actualizar el gist) + `MemoryGitHub` para
     las pruebas, `unlock` (frase → clave, comprueba contra la cuenta) y `sync_once`. El cliente HTTP real
     (`github::http::HttpGitHub`, `ureq` 3 con el TLS de Windows) está detrás del feature `net`: compila
     (`cargo build -p astro-core --features net`) pero todavía no se probó contra GitHub (falta el Client ID de la
     OAuth App, hoy `PENDIENTE` igual que en C#).
   - Pruebas: `cargo test -p astro-core` (ida y vuelta, frase incorrecta, vector fijo generado por C#, casos de mezcla,
     dos PCs contra el mismo gist en memoria). Las dependencias se compilan optimizadas también en debug
     (`[profile.dev.package."*"]`) para que las 600.000 vueltas no tarden.

5. **El spike compila, abre y navega** (29/11). Tres arreglos de la cadena:
   - `windows`/`windows-core` en 0.62, la versión que usa `webview2-com` 0.39.
   - **Enlazador lld**: `rust/.cargo/config.toml` agrega `-C link-arg=-BD:/Tools/llvm-mingw/lld-gcc/` y el gcc de
     rustup ejecuta ese `ld.exe`, que es lld (enlaces duros a `llvm-mingw\bin\ld.lld.exe` y sus DLL: no ocupan
     espacio). Con el GNU ld 2.44 de rustup, todo exe que use el crate `windows` caía antes de `main` (0xC0000005):
     cuando dos crates traen bibliotecas raw-dylib de la misma DLL (`windows` y `windows-core` con kernel32.dll), GNU
     ld deja esas ranuras de la IAT fuera de todo descriptor y Windows no las completa (visto con
     `llvm-readobj --coff-imports` y `lldb` de llvm-mingw). `-fuse-ld=lld` no sirve: ese gcc se lo pasa al enlazador.
     Y el `ld` de `llvm-mingw\bin` es un script de shell que falla con muchos objetos ("Argument list too long").
     Si se borra `D:\Tools\llvm-mingw\lld-gcc`, se rehace con `New-Item -ItemType HardLink` de `ld.exe` →
     `bin\ld.lld.exe`, `libLLVM-23.dll`, `libc++.dll` y `libunwind.dll`.
   - `WebView2Loader.dll` al lado del exe: con GNU, `webview2-com-sys` la enlaza dinámica (sin ella: 0xC0000135).
     `rust/astro/build.rs` la copia a `target/<perfil>/` desde el registro de cargo, en la versión de `Cargo.lock`. El
     instalador la tendrá que llevar, como la versión C#.
   - `--automation`: ventana fuera de pantalla, sin activarse ni barra de tareas (ver punto 7).
   - **Medición** (example.com, 12 s, oculto): `astro.exe` **3,5 MB privados** (17,5 MB working set, 0,05 s de
     procesador) contra 75 MB y 11,5 s del `Navegador.exe` C#; exe de 0,34 MB. WebView2: 6 procesos, 171 MB (la
     página es mínima; no se compara con los 566 MB de C#, que tenía pestañas reales).
6. **`Navegador.Core` portado a `astro-core`** (29/11): `settings`, `hibernation`, `page_costs`, `session_store`,
   `snapshot_files`, `event_log`, `browser_data`, `internal_pages`, `url_input`, `https_upgrade`, `block_list`,
   `meeting_sites`, `meeting_mix`, `integration_store` (incluye `AudioFrame` y `WebSocketHandshake`, con SHA-1 propio),
   `mcp_config` (incluye lo de `McpRegistration` de C#: rutas de cada IA, `.bak` y reemplazo atómico) y `voz_protocol`
   (el pipe con `astro-voz.exe`). Glossary/Phrasebook/PhraseSegmenter/MeetingNotes quedan en C# con el traductor.
   - Todos los casos de las pruebas C# portados, más idas y vueltas de cada archivo: lo que escribe C# se lee y se
     vuelve a escribir con los mismos bytes (el `data.json` real se probó así). 123 pruebas en `cargo test -p astro-core`.
   - `net_json`: único escritor de JSON, igual a System.Text.Json (sangría de 2 espacios, `\r\n`, escapes de
     `JavaScriptEncoder.Default` y del relajado que usa el archivo de las IAs, doubles como .NET). Todo JSON de Astro
     pasa por ahí.
   - Diferencias conocidas, todas en archivos dañados o raros: un `null` en `AllowSites` o propiedades duplicadas
     dejan los valores de fábrica (C# los aceptaba); `Title`/campos de texto en `null` se reescriben como `""`; una
     fecha sin `Z` que no sea la por defecto se reescribe con `Z`; en el JSON de las IAs los números se reformatean
     (`1.0` → `1`; igualarlo pide `arbitrary_precision` de serde_json); archivos en UTF-16 no se leen (sólo UTF-8 con o
     sin BOM). La hora local la pasa quien llama (chrono no tiene el feature `clock`).
7. **Ventana con Slint** (29/11, elegido por Gonzalo; licencia libre "Royalty-free 2.0": la atribución es el
   `AboutSlint` de "Acerca de Astro" en el menú). Renderizador por software, sin OpenGL.
   - `astro/ui/app.slint`: pestañas en la barra de título (210×34, activa `#35363A`, hover, cerrar, clic del medio
     cierra, punto que late mientras carga), `+`, espacio para arrastrar (doble clic maximiza), minimizar/maximizar/
     cerrar propios, barra con atrás/adelante/recargar-detener, dirección en píldora (borde de acento con foco,
     "Buscá o escribí una dirección"), favorito, menú y barra de carga de 2 px. Colores y medidas de la versión C#.
   - `astro/src/browser.rs`: una vista WebView2 por pestaña, hija de la ventana de Slint; sólo la activa visible en
     el hueco de la página. Título, dirección, atrás/adelante, carga, `window.open` → pestaña nueva, páginas internas
     (nueva pestaña e historial de `astro-core`), favoritos en `data.json`. Los eventos de WebView2 se aplican en la
     vuelta siguiente del bucle de Slint (`defer`) para no pisar un préstamo en curso.
   - `shortcuts.rs`: Ctrl+T, Ctrl+W, Ctrl+L, Ctrl+Tab, Alt+←/→ y F5 con el foco en la página
     (`AcceleratorKeyPressed`). Menú nativo de Windows (todavía sin modo oscuro).
   - Sin marco de Windows: el borde de 5 px para redimensionar es de Slint (`drag_resize_window` de winit) y la vista
     WebView2 lo deja libre (una ventana hija tapa los clics). Maximizada, la página ocupa todo.
   - `--automation [--data-dir X] <url>`: recorrido oculto fijo (abre la URL, pestaña nueva, escribe `example.org` en
     la barra, vuelve a la primera, captura de la interfaz en `%TEMP%\astro-ui.bmp`) con todo en
     `%TEMP%\astro-automation.log`. Todavía no lee el archivo de pasos de la versión C# (punto 10 del plan).
   - **Medición, mismo recorrido** (example.com + example.org, oculto, carpeta de datos vacía): `astro.exe`
     **9,5 MB privados** contra **75,6 MB** del `Navegador.exe` C# 0.10.0; WebView2 140,7 MB contra 216,8 MB (C# además
     precalienta una pestaña de repuesto). Exe de 11,9 MB.
   - Comparada con la captura de la versión C#: mismas alturas, colores y forma; faltan el candado de la dirección y
     el botón del traductor (etapas 4 y 5).

## Compilar
```
cd D:\Repos\Navegador\rust
cargo build --release -p astro
cargo test -p astro-core
target\release\astro.exe --automation --data-dir %TEMP%\astro-prueba https://example.com
```
En la bash de omp, `cargo` no está en el PATH: usar `/c/Users/gonza/.cargo/bin/cargo.exe`. Si vuelve un problema de
enlace, la salida de fondo es instalar Visual Studio Build Tools (pide administrador) y pasar a
`x86_64-pc-windows-msvc`.

## Próximos pasos (plan por etapas)
1. ~~Que el spike compile y abra; medir memoria~~ (hecho, punto 5).
2. ~~Portar `Navegador.Core` a `astro-core`~~ (hecho, punto 6).
3. ~~Ventana~~ (hecho con Slint, punto 7). Falta: menús en modo oscuro, ícono de la ventana, buscar en la página.
4. Pestañas WebView2 con todo lo de la 0.9.3: dormir/descartar, tope de RAM, fotos, sesión, bloqueo, HTTPS primero,
   permisos, buscar, zoom, descargas, imprimir, ventana privada, una sola instancia, navegador predeterminado, motor de
   repuesto, barra de carga.
5. API local (WebSocket) y MCP; modo reunión con el `astro-voz.exe` de C#.
6. **Ventana de Ajustes por secciones** (como la de C# 0.10.0, que reemplaza abrir `settings.json` en el Bloc de
   notas): mismas secciones y textos que la versión C# (general e inicio, búsqueda, privacidad y bloqueo, rendimiento y
   memoria, cuenta y sincronización, IA/MCP y API local, reuniones), con el botón **Hacer predeterminado** (navegador
   predeterminado) y **Restablecer ajustes** con confirmación (`Settings.ResetToDefaults()`: todo a los valores de
   fábrica). Ventana nativa, sin JavaScript.
7. **Panel de extensiones con un apartado por extensión**: cada extensión es una fila propia con su nombre y un solo
   detalle corto (p. ej. Traductor de reuniones: "Traduce las reuniones de Meet, Zoom y Teams"); nada de varios
   checks por extensión. Las opciones finas van a su sección de Ajustes.
8. **Cuenta de GitHub y sincronización cifrada**: conectar con Device Flow (copiar el código, abrir
   github.com/login/device), pedir la frase ("creá una frase" si la cuenta está vacía, "la frase que usaste" si ya hay
   datos), sincronizar favoritos, historial y ajustes (cada uno se puede apagar; no pestañas) con debounce de ~20 s
   después de cada cambio, y "Desconectar" (borra token y clave locales; los datos de la cuenta quedan). Token y clave
   guardados con DPAPI. Usa `astro-core::sync` (ya hecho) y el mismo gist que la versión C#: se puede pasar de una a
   otra sin perder nada. Falta: `HttpGitHub` probado contra GitHub y el servicio con hilo propio que avise a la UI.
9. **MCP nativo**: el servidor MCP (`navegador-mcp.exe` en C#; en Rust otro binario del workspace) con los métodos
   nuevos de la API local: `bookmarks.list/add/remove`, `history.search`, `sync.status/now`,
   `tabs.close/navigate/back/forward/reload`; permisos nuevos `data.read` (ver favoritos e historial) y `data.write`
   (agregar/quitar favoritos y sincronizar). Las ventanas privadas siguen invisibles para la API. Botón en Ajustes que
   registra Astro en Claude Desktop, Claude Code, Cursor y omp (`mcpServers["astro"]` en el JSON de cada uno,
   conservando el resto y con copia `.bak` antes de escribir), igual que `McpRegistration` de C#.
10. Pruebas ocultas equivalentes a `--automation` y comparación con la versión C# antes de reemplazarla.
