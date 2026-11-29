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
   - `astro-core`: vacío todavía (sólo `version()`), con serde y serde_json.
   - `astro`: **spike** en `src/main.rs`: ventana Win32 + una vista WebView2 (crates `windows` 0.61 y
     `webview2-com` 0.39) que navega a una URL. Sirve para confirmar que la cadena compila y enlaza y para medir la
     memoria propia.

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
6. Pruebas ocultas equivalentes a `--automation` y comparación con la versión C# antes de reemplazarla.
