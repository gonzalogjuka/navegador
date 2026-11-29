# Prueba oculta del servidor MCP de Astro: navegador-mcp.exe hablado por stdio como lo haría un cliente de IA, contra un
# navegador oculto (--automation, carpeta temporal, API en un puerto libre) que además tiene abierta una ventana privada.
# No usa ninguna IA: los pedidos MCP están escritos a mano.
#   powershell -ExecutionPolicy Bypass -File tools/smoke/mcp.ps1 [-Exe dist\Navegador.exe] [-Keep]
# El MCP arranca con un token de una versión anterior (sólo tabs.read, tabs.control y meeting.control): Astro pregunta
# sólo por los permisos nuevos (captura "permiso-mcp") y, al aprobarlos, los suma al mismo permiso, sin token nuevo.
# Controles: initialize y tools/list; list_tabs no muestra la ventana privada; read_page lee la página; open_url y
# navigate rechazan file:, javascript: y data:; set_meeting_mode; navigate, go_back, go_forward y reload; favoritos
# (agregar, listar, no duplicar, quitar); search_history; sync_status y sync_now sin cuenta; close_tab cierra pero no
# la última pestaña; una herramienta inexistente da error.
param([string]$Exe = (Join-Path $PSScriptRoot '..\..\dist\Navegador.exe'), [switch]$Keep)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path $Exe).Path
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$page = ([Uri](Resolve-Path (Join-Path $PSScriptRoot 'reunion.html')).Path).AbsoluteUri
$work = Join-Path $env:TEMP ("nav-mcp-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
$data = Join-Path $work 'datos'
New-Item -ItemType Directory $data | Out-Null
$probe = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0); $probe.Start()
$port = $probe.LocalEndpoint.Port; $probe.Stop()
@{ BrowserArguments = '--process-per-site --use-fake-device-for-media-stream --autoplay-policy=no-user-gesture-required'; ApiPort = $port; VozEnabled = $false } |
    ConvertTo-Json | Set-Content (Join-Path $data 'settings.json') -Encoding UTF8

# Permiso viejo: el que dejaba navegador-mcp 0.1 (Astro guarda sólo el SHA-256 del token).
$tokenFile = Join-Path $work 'mcp-token.txt'
$oldToken = 'token-de-prueba-' + [guid]::NewGuid().ToString('N')
[IO.File]::WriteAllText($tokenFile, $oldToken)
$sha = [Security.Cryptography.SHA256]::Create()
$oldHash = [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($oldToken))).Replace('-', '')
@{ Grants = @(@{ App = 'navegador-mcp'; TokenSha256 = $oldHash; Scopes = @('tabs.read', 'tabs.control', 'meeting.control'); CreatedUtc = '2026-01-01T00:00:00Z' }) } |
    ConvertTo-Json -Depth 5 | Set-Content (Join-Path $data 'integrations.json') -Encoding UTF8

$dotnet = (Get-Command dotnet -ErrorAction SilentlyContinue).Source
if (-not $dotnet) { $dotnet = Join-Path $env:LOCALAPPDATA 'Microsoft\dotnet\dotnet.exe' }
& $dotnet build (Join-Path $repo 'src\Navegador.Mcp') -c Release -o (Join-Path $work 'mcp') --nologo -v q | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'No compila src\Navegador.Mcp' }

$steps = "go $page`nwait 1500`nprivate`nwait 1500`nmain`nwaitapproval`nshot permiso-mcp`napiapprove`nwait 45000`nclose`n"
$stepsFile = Join-Path $work 'pasos.txt'
Set-Content -Path $stepsFile -Value $steps -Encoding UTF8
$browser = Start-Process -FilePath $Exe -ArgumentList @('--data-dir', "`"$data`"", '--automation', "`"$stepsFile`"") -PassThru
for ($i = 0; $i -lt 100 -and -not (Test-Path (Join-Path $data 'api.json')); $i++) { Start-Sleep -Milliseconds 100 }

$psi = [Diagnostics.ProcessStartInfo]::new((Join-Path $work 'mcp\navegador-mcp.exe'), "--data-dir `"$data`" --token-file `"$tokenFile`"")
$psi.RedirectStandardInput = $true; $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true
$psi.UseShellExecute = $false; $psi.CreateNoWindow = $true
$psi.StandardOutputEncoding = [Text.UTF8Encoding]::new($false)
$mcp = [Diagnostics.Process]::Start($psi)
$stdin = [IO.StreamWriter]::new($mcp.StandardInput.BaseStream, [Text.UTF8Encoding]::new($false)); $stdin.AutoFlush = $true
$script:nextId = 0
function Invoke-Mcp([string]$method, $params) {
    $id = ++$script:nextId
    $stdin.WriteLine((@{ jsonrpc = '2.0'; id = $id; method = $method; params = $params } | ConvertTo-Json -Depth 10 -Compress))
    $deadline = (Get-Date).AddSeconds(40)
    while ((Get-Date) -lt $deadline) {
        $task = $mcp.StandardOutput.ReadLineAsync()
        if (-not $task.Wait(40000)) { break }
        $r = $task.Result | ConvertFrom-Json
        if ($r.id -eq $id) { return $r }
    }
    throw "sin respuesta a $method"
}
function Invoke-Tool([string]$name, $arguments = @{}) {
    $r = Invoke-Mcp 'tools/call' @{ name = $name; arguments = $arguments }
    [pscustomobject]@{ Error = [bool]$r.result.isError; Text = $r.result.content[0].text }
}
function Get-Tabs { (Invoke-Tool 'list_tabs').Text | ConvertFrom-Json }

$results = [ordered]@{}
$init = Invoke-Mcp 'initialize' @{ protocolVersion = '2025-06-18'; capabilities = @{}; clientInfo = @{ name = 'prueba'; version = '1' } }
$stdin.WriteLine('{"jsonrpc":"2.0","method":"notifications/initialized"}')
$tools = (Invoke-Mcp 'tools/list' @{}).result.tools.name
$list1 = Invoke-Tool 'list_tabs'                                      # espera la ampliación del permiso
$tabs1 = $list1.Text | ConvertFrom-Json
$reunionTab = ($tabs1 | Where-Object { $_.url -like 'file:*reunion.html' }).id
$read = Invoke-Tool 'read_page'
$badFile = Invoke-Tool 'open_url' @{ url = 'file:///C:/Windows/win.ini' }
$badJs = Invoke-Tool 'open_url' @{ url = 'javascript:alert(1)' }
$badData = Invoke-Tool 'open_url' @{ url = 'data:text/html,hola' }
$open = Invoke-Tool 'open_url' @{ url = 'https://example.com/' }
$webTab = ($open.Text | ConvertFrom-Json).tab
Start-Sleep -Seconds 3
$meeting = Invoke-Tool 'set_meeting_mode' @{ on = $true; tab = $reunionTab }
$back = Invoke-Tool 'activate_tab' @{ tab = $reunionTab }
$tabs2 = Get-Tabs

# Navegar una pestaña que no es la activa, ir y volver, recargar.
$navBad = Invoke-Tool 'navigate' @{ tab = $webTab; url = 'file:///C:/Windows/win.ini' }
$nav = Invoke-Tool 'navigate' @{ tab = $webTab; url = 'https://example.org/' }
Start-Sleep -Seconds 3
$urlNav = (Get-Tabs | Where-Object { $_.id -eq $webTab }).url
$goBack = Invoke-Tool 'go_back' @{ tab = $webTab }
Start-Sleep -Seconds 3
$urlBack = (Get-Tabs | Where-Object { $_.id -eq $webTab }).url
$goForward = Invoke-Tool 'go_forward' @{ tab = $webTab }
Start-Sleep -Seconds 3
$urlForward = (Get-Tabs | Where-Object { $_.id -eq $webTab }).url
$noForward = Invoke-Tool 'go_forward' @{ tab = $webTab }
$reload = Invoke-Tool 'reload' @{ tab = $webTab }

# Favoritos e historial (las páginas file: no van al historial; las https sí).
$bmAdd = Invoke-Tool 'add_bookmark' @{ url = 'https://example.com/'; title = 'Ejemplo de prueba' }
$bmAgain = Invoke-Tool 'add_bookmark' @{ url = 'https://example.com' }
$bmBad = Invoke-Tool 'add_bookmark' @{ url = 'javascript:alert(1)' }
$bmList1 = (Invoke-Tool 'list_bookmarks').Text | ConvertFrom-Json
$bmRemove = Invoke-Tool 'remove_bookmark' @{ url = 'https://example.com/' }
$bmList2 = @((Invoke-Tool 'list_bookmarks').Text | ConvertFrom-Json)
$hist = Invoke-Tool 'search_history' @{ query = 'EXAMPLE' }
$histRows = @($hist.Text | ConvertFrom-Json)
$histOne = @((Invoke-Tool 'search_history' @{ limit = 1 }).Text | ConvertFrom-Json)

# Sincronización: la carpeta de prueba no tiene cuenta.
$syncStatus = Invoke-Tool 'sync_status'
$syncNow = Invoke-Tool 'sync_now'

# Cerrar: la pestaña web sí; la última de la ventana no.
$close = Invoke-Tool 'close_tab' @{ tab = $webTab }
$tabs3 = @(Get-Tabs)
$closeLast = Invoke-Tool 'close_tab' @{ tab = $reunionTab }
$unknown = Invoke-Tool 'borrar_todo'
$stdin.Close(); $mcp.WaitForExit(5000) | Out-Null
$stderr = $mcp.StandardError.ReadToEnd()
$browser.WaitForExit()

$log = Get-ChildItem (Join-Path $data 'logs') -Filter 'session-*.jsonl' | Select-Object -First 1
$events = Get-Content $log.FullName | ForEach-Object { $_ | ConvertFrom-Json }
$errors = @($events | Where-Object { $_.name -in 'automation_error', 'api_error', 'error' })
$asked = $events | Where-Object { $_.name -eq 'api_approval_asked' } | Select-Object -First 1
$approval = $events | Where-Object { $_.name -eq 'api_approval' } | Select-Object -First 1
$grants = @((Get-Content (Join-Path $data 'integrations.json') -Raw | ConvertFrom-Json).Grants)
$status = $syncStatus.Text | ConvertFrom-Json

$checks = [ordered]@{
    'initialize y tools/list (16 herramientas)'      = { $init.result.serverInfo.name -eq 'astro' -and @($tools).Count -eq 16 }
    'ampliación: pregunta sólo data.read/write'      = { $asked -and $asked.more -and $asked.scopes -eq 'data.read,data.write' -and $approval.allowed }
    'ampliación: mismo token, 5 permisos'            = { $grants.Count -eq 1 -and $grants[0].TokenSha256 -eq $oldHash -and @($grants[0].Scopes).Count -eq 5 -and ([IO.File]::ReadAllText($tokenFile) -eq $oldToken) }
    'list_tabs: sólo la ventana normal'              = { -not $list1.Error -and @($tabs1).Count -eq 1 -and $reunionTab }
    'read_page: lee el texto de la página'           = { -not $read.Error -and $read.Text -match 'Reunión de prueba' }
    'open_url: rechaza file:, javascript:, data:'    = { $badFile.Error -and $badJs.Error -and $badData.Error }
    'open_url: abre https'                           = { -not $open.Error -and (@($tabs2 | Where-Object { $_.url -like 'https://example.com*' }).Count -eq 1) }
    'set_meeting_mode: activa el modo reunión'       = { -not $meeting.Error -and ($tabs2 | Where-Object { $_.id -eq $reunionTab }).meeting -eq $true }
    'activate_tab: vuelve a la pestaña'              = { -not $back.Error -and ($tabs2 | Where-Object { $_.id -eq $reunionTab }).active -eq $true }
    'navigate: rechaza file: y navega https'         = { $navBad.Error -and -not $nav.Error -and $urlNav -like 'https://example.org*' }
    'go_back / go_forward'                           = { -not $goBack.Error -and $urlBack -like 'https://example.com*' -and -not $goForward.Error -and $urlForward -like 'https://example.org*' -and $noForward.Error }
    'reload'                                         = { -not $reload.Error }
    'favoritos: agrega, no duplica, rechaza js:'     = { -not $bmAdd.Error -and ($bmAdd.Text | ConvertFrom-Json).added -and -not $bmAgain.Error -and $bmBad.Error -and @($bmList1 | Where-Object { $_.url -eq 'https://example.com/' -and $_.title -eq 'Ejemplo de prueba' }).Count -eq 1 }
    'favoritos: quita'                               = { -not $bmRemove.Error -and ($bmRemove.Text | ConvertFrom-Json).removed -and @($bmList2 | Where-Object { $_.url -eq 'https://example.com/' }).Count -eq 0 }
    'search_history: busca y limita'                 = { -not $hist.Error -and @($histRows | Where-Object { $_.url -like 'https://example.*' }).Count -ge 1 -and @($histRows | Where-Object { $_.url -like 'file:*' }).Count -eq 0 -and $histOne.Count -eq 1 }
    'sync_status sin cuenta; sync_now da error'      = { -not $syncStatus.Error -and $status.signedIn -eq $false -and $syncNow.Error }
    'close_tab: cierra, pero no la última'           = { -not $close.Error -and $tabs3.Count -eq 1 -and $closeLast.Error }
    'herramienta inexistente: error'                 = { $unknown.Error }
    'sin errores en el navegador'                    = { $errors.Count -eq 0 }
}
$fail = $false
foreach ($k in $checks.Keys) {
    $ok = [bool](& $checks[$k])
    if (-not $ok) { $fail = $true }
    "{0,-46} {1}" -f $k, ($(if ($ok) { 'OK' } else { 'FALLA' }))
}
''
"herramientas   $($tools -join ', ')"
"permiso        pedido: $($asked.scopes) · guardado: $(@($grants | ForEach-Object { $_.Scopes -join ',' }) -join ' | ')"
"pestañas       antes: $(@($tabs1).Count) · después: $(($tabs2 | ForEach-Object { "$($_.id) $($_.url) activa=$($_.active) reunion=$($_.meeting)" }) -join ' | ')"
"navegación     $urlNav → atrás $urlBack → adelante $urlForward"
"rechazos       file: $($badFile.Text) · javascript: $($badJs.Text) · última pestaña: $($closeLast.Text)"
"sync_now       $($syncNow.Text)"
"read_page      $(($read.Text -split "`n" | Select-Object -First 3) -join ' / ')"
foreach ($e in $errors) { "error          $($e | ConvertTo-Json -Compress)" }
if ($stderr) { "mcp stderr     $($stderr.Trim())" }
if ($Keep -or $fail) { "carpeta        $work" } else { Start-Sleep 3; Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue }
''
if ($fail) { 'RESULTADO: FALLA'; exit 1 } else { 'RESULTADO: OK' }
