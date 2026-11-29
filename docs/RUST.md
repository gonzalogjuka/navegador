# Paso de Astro a Rust: dónde quedó (2026-11-28, frenado a pedido de Gonzalo)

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

## Dónde se frenó
- Probado y descartado: enlazar con el clang de llvm-mingw (`lld: unable to find library -lgcc_eh / -lgcc`).
- **Última prueba** (enlazar con el gcc propio de rustup + `llvm-dlltool`, config actual): **la cadena funciona**:
  compilaron y enlazaron todas las dependencias y sus build scripts. Falla sólo el código del spike (9 errores de tipos):
  `webview2-com` 0.39 usa `windows` **0.62** y el spike pide 0.61 (por eso `HSTRING`→`PCWSTR` y `?` no convierten
  los errores). Primer paso de mañana: en `rust/astro/Cargo.toml` pasar `windows` y `windows-core` a la versión que
  usa `webview2-com` (`cargo tree -p webview2-com --depth 1`), ajustar el spike y compilar:
  ```
  cd D:\Repos\Navegador\rust
  cargo build --release -p astro
  target\release\astro.exe https://example.com
  ```
  En la bash de omp, `cargo` está en `C:\Users\gonza\.cargo\bin` (el PATH de esa bash va con `;` y barras de Windows).
- Si después aparece otro problema de enlace: opciones en orden (1) shims `libgcc.a`/`libgcc_eh.a` apuntando a
  `libunwind.a` de llvm-mingw y enlazar con su clang; (2) instalar Visual Studio Build Tools (pide administrador) y
  pasar a `x86_64-pc-windows-msvc`, que es la cadena recomendada.

## Próximos pasos (plan por etapas)
1. Que el spike compile y abra; medir memoria privada de `astro.exe` contra los 75 MB de Navegador.exe.
2. Portar `Navegador.Core` a `astro-core` con sus tests (Settings, HibernationPolicy, BlockList, HttpsUpgrade,
   UrlInput, InternalPages, BrowserData, SessionStore, EventLog, PageCosts, SnapshotFiles, MeetingSites, MeetingMix,
   IntegrationStore, VozProtocol). Sin Glossary/Phrasebook/PhraseSegmenter/MeetingNotes: son del traductor.
3. Ventana: barra de título propia (DWM + WM_NCCALCSIZE/WM_NCHITTEST), pestañas y barra dibujadas con Direct2D y
   DirectWrite (íconos de Segoe Fluent Icons), barra de dirección como control EDIT nativo en oscuro, menús nativos en
   modo oscuro. Decidir antes con Gonzalo si Direct2D propio o Slint (licencia libre con atribución).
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
