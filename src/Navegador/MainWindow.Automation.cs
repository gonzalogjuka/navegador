using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Navegador.Core;

namespace Navegador;

/// <summary>
/// Pruebas de humo sin teclas simuladas: Navegador.exe --automation pasos.txt ejecuta los pasos dentro de la app,
/// así no depende del foco ni puede escribir en otra ventana. Una orden por línea; '#' comenta.
///   wait MS · go TEXTO · newtab [TEXTO] · tab N · sleep N · bookmark · find TEXTO · findclose · zoom +|-|0
///   history · menu · extensions (panel de extensiones) · meetingmenu (menú de la píldora de la reunión) · tabmenu N · closemenus · private · main · toprivate (ir a la ventana privada abierta) · shot NOMBRE · close
///   settings [SECCIÓN] (abre Ajustes oculta: general, cuenta, privacidad, rendimiento, extensiones, extensiones/traductor, ia, avanzado)
///   settingsshot NOMBRE (captura de Ajustes) · settingsclose
///   js CÓDIGO (resultado al log) · cleardata (borra datos sin preguntar)
///   meeting on|off · meetingvoice auto|original|translated|both · translator tone|off · meetingstate (al log) · msgprobe
///   apiapprove · apideny (contesta el pedido de permiso de una app) · forgetapps · waitapproval · waittranslator on|off [SEGUNDOS]
///   type TEXTO (escribe en el campo enfocado como una persona: eventos de entrada reales, vía CDP Input.insertText)
///   perm KIND STATE (permiso del sitio, como el menú del candado: perm Microphone Deny) · lockstate (candado al log) · lockmenu
/// Las capturas (interfaz + página + menú abierto, aunque la ventana esté tapada) van a &lt;datos&gt;\shots\NOMBRE.png.
/// </summary>
public partial class MainWindow
{
    private ContextMenu? _openMenu;
    private Meeting.TestToneTranslator? _testTranslator;
    /// <summary>Elemento debajo del cual se dibuja el menú en la captura (botón ⋮ o pestaña).</summary>
    private FrameworkElement? _menuAnchor;

    /// <summary>
    /// Ejecuta los pasos y al final cierra la app siempre (aunque falte el archivo, falle un paso o no haya "close"):
    /// en modo prueba las ventanas están fuera de pantalla y una que quedara abierta sería invisible.
    /// </summary>
    private async Task RunAutomationAsync(string path)
    {
        var target = this;
        try
        {
            foreach (var raw in await File.ReadAllLinesAsync(path))
            {
                var line = raw.Trim();
                if (line.Length == 0 || line.StartsWith('#')) continue;
                var sp = line.IndexOf(' ');
                var cmd = sp < 0 ? line : line[..sp];
                var arg = sp < 0 ? "" : line[(sp + 1)..].Trim();
                // Siempre al log de la app: el de una ventana privada no escribe.
                _app.Log.Event("automation_step", ("cmd", cmd), ("arg", arg), ("private", target._isPrivate));
                try
                {
                    await target.RunStepAsync(cmd, arg, w => target = w);
                }
                catch (Exception ex)
                {
                    _app.Log.Event("automation_error", ("cmd", cmd), ("message", ex.Message));
                }
            }
        }
        catch (IOException ex)
        {
            _app.Log.Event("automation_error", ("cmd", "(archivo)"), ("message", ex.Message));
        }
        _app.Log.Event("automation_done");
        Application.Current.Shutdown();
    }

    private async Task RunStepAsync(string cmd, string arg, Action<MainWindow> switchTo)
    {
        switch (cmd)
        {
            case "wait": await Task.Delay(int.Parse(arg)); break;
            case "go": NavigateLikeEnter(arg); break;
            case "newtab":
                await OpenBlankTabAsync();
                if (arg.Length > 0) NavigateLikeEnter(arg);
                break;
            case "tab": await ActivateAsync(_tabs[int.Parse(arg)]); break;
            case "js":
                var result = await _active!.Core!.ExecuteScriptAsync(arg);
                _app.Log.Event("automation_js", ("result", result)); // el log de la ventana privada no escribe
                break;
            case "cleardata": await ClearBrowsingDataAsync(confirm: false); break;
            case "type":
                await _active!.Core!.CallDevToolsProtocolMethodAsync("Input.insertText",
                    System.Text.Json.JsonSerializer.Serialize(new { text = arg }));
                break;
            case "sleep":
                var t = _tabs[int.Parse(arg)];
                if (t.CanSleep) await ApplyAsync(new PolicyDecision(t.Id, HibernateAction.Discard, "manual"));
                RefreshStatus();
                break;
            case "bookmark": ToggleBookmark(); break;
            case "find": OpenFind(); FindBox.Text = arg; break;
            case "findclose": CloseFind(); break;
            case "zoom": Zoom(arg == "+" ? 1 : arg == "-" ? -1 : 0); break;
            case "history": await OpenOrActivateInternalAsync(InternalPages.History); break;
            case "menu": Menu_Click(MenuButton, new RoutedEventArgs()); break;
            case "extensions": ShowExtensionsMenu(); break;
            case "meetingmenu": ShowMeetingMenu(); break;
            case "settings":
                // Se abre como las ventanas de prueba: fuera de la pantalla, sin foco y sin barra de tareas.
                OpenSettings(arg.Length > 0 ? arg : null);
                await Task.Delay(300);
                break;
            case "settingsshot":
                if (SettingsWindow.Current is not { } settingsWindow) throw new InvalidOperationException("Ajustes no está abierta");
                await settingsWindow.ShotAsync(Path.Combine(_app.Paths.Root, "shots", arg + ".png"));
                break;
            case "settingsclose": SettingsWindow.CloseIfOpen(); break;
            case "tabmenu":
                if (TabList.ItemContainerGenerator.ContainerFromIndex(int.Parse(arg)) is DependencyObject c
                    && VisualTreeHelper.GetChildrenCount(c) > 0 && VisualTreeHelper.GetChild(c, 0) is FrameworkElement fe
                    && fe.ContextMenu is { } cm)
                {
                    // No se abre (un menú no puede quedar fuera de la pantalla): se dibuja en la próxima captura.
                    cm.DataContext = fe.DataContext;
                    _openMenu = cm;
                    _menuAnchor = fe;
                }
                break;
            case "closemenus":
                _openMenu = null;
                _menuAnchor = null;
                break;
            case "private":
                var w = _app.OpenWindow(null, isPrivate: true);
                for (var i = 0; i < 100 && w._active?.Core is null; i++) await Task.Delay(100);
                switchTo(w);
                break;
            case "main":
                switchTo(Application.Current.Windows.OfType<MainWindow>().First(m => !m._isPrivate));
                break;
            case "toprivate":
                switchTo(Application.Current.Windows.OfType<MainWindow>().First(m => m._isPrivate));
                break;
            case "meeting": await SetMeetingAsync(_active!, arg == "on"); break;
            case "meetingvoice": SetMeetingVoice(_active!, Enum.Parse<MeetingVoice>(arg, ignoreCase: true)); break;
            case "translator":
                // Traductor de prueba: "tone" conecta el tono de 440 Hz, "off" lo desconecta.
                if (arg == "tone") _app.Meetings.Connect(_testTranslator ??= new Meeting.TestToneTranslator(_app.Meetings));
                else if (_testTranslator is not null) _app.Meetings.Disconnect(_testTranslator);
                break;
            case "apiapprove": AnswerApproval(true); break;
            case "apideny": AnswerApproval(false); break;
            case "forgetapps": ForgetApps(); break;
            case "waitapproval": await WaitUntilAsync(() => _approval is not null, "waitapproval"); break;
            case "waittranslator":
                // Espera a que un traductor (una app, o el incorporado) se conecte ("on") o se vaya ("off"): las
                // pruebas se sincronizan con lo que pasa, no con tiempos fijos. "on N": hasta N segundos (la primera vez
                // el traductor incorporado baja sus modelos).
                var wait = arg.Split(' ');
                await WaitUntilAsync(() => _app.Meetings.TranslatorConnected == (wait[0] == "on"), "waittranslator " + arg,
                    wait.Length > 1 ? TimeSpan.FromSeconds(int.Parse(wait[1])) : null);
                break;
            case "meetingstate": _active!.Core!.PostWebMessageAsJson("""{"t":"state"}"""); break;
            case "msgprobe":
                // Escucha el canal página→app de la pestaña activa: cada mensaje que llegue queda en el log
                // (probe_message). Sirve para comprobar que fuera del modo reunión el canal no deja pasar nada.
                var probed = _active!;
                probed.Core!.WebMessageReceived += (_, e) =>
                    _app.Log.Event("probe_message", ("tab_id", probed.Id), ("message", e.WebMessageAsJson));
                break;
            case "perm":
                // perm Microphone|Camera|… Allow|Deny|Default: lo mismo que elegirlo en el menú del candado.
                var p = arg.Split(' ');
                await SetSitePermissionAsync(_active!, OriginOf(_active!.Url)!, Enum.Parse<Microsoft.Web.WebView2.Core.CoreWebView2PermissionKind>(p[0]),
                    Enum.Parse<Microsoft.Web.WebView2.Core.CoreWebView2PermissionState>(p[1]), reload: false);
                break;
            case "lockstate": // candado al log: ícono y aviso de permisos
                _app.Log.Event("automation_lock", ("glyph", ((int)LockIcon.Text.FirstOrDefault()).ToString("X")), ("tooltip", LockIcon.ToolTip?.ToString()));
                break;
            case "lockmenu": Lock_Click(LockIcon, null!); await Task.Delay(500); break;
            case "shot": await ShotAsync(arg); break;
            case "close": Close(); break;
            default: throw new ArgumentException($"orden desconocida: {cmd}");
        }
    }

    /// <summary>Espera hasta 30 s a que se cumpla la condición; si no, el paso falla (automation_error).</summary>
    private static async Task WaitUntilAsync(Func<bool> condition, string what, TimeSpan? timeout = null)
    {
        var until = DateTime.UtcNow + (timeout ?? TimeSpan.FromSeconds(30));
        while (DateTime.UtcNow < until)
        {
            if (condition()) return;
            await Task.Delay(100);
        }
        throw new TimeoutException($"{what}: no pasó en {(timeout ?? TimeSpan.FromSeconds(30)).TotalSeconds:0} s");
    }

    /// <summary>Lo mismo que escribir en la barra y apretar Enter: navega y pasa el foco a la página.</summary>
    private void NavigateLikeEnter(string text)
    {
        Navigate(_active!, UrlInput.Resolve(text, _settings.SearchUrl));
        _active!.WebView?.Focus();
    }

    /// <summary>
    /// Captura que no depende de lo que haya en pantalla: la interfaz se dibuja con WPF, el contenido de la página con
    /// CapturePreviewAsync de WebView2 y el menú abierto (si hay) encima, en su posición.
    /// </summary>
    private async Task ShotAsync(string name)
    {
        await Task.Delay(300);
        var root = (FrameworkElement)Content;
        var dpi = VisualTreeHelper.GetDpi(this);
        int W(double v) => (int)Math.Ceiling(v * dpi.DpiScaleX);
        int H(double v) => (int)Math.Ceiling(v * dpi.DpiScaleY);

        var chrome = new RenderTargetBitmap(W(root.ActualWidth), H(root.ActualHeight), dpi.PixelsPerInchX, dpi.PixelsPerInchY, PixelFormats.Pbgra32);
        chrome.Render(root);

        BitmapSource? page = null;
        if (_active?.Core is { } core && _active.WebView?.Visibility == Visibility.Visible)
        {
            using var ms = await CapturePreviewAsync(core, Microsoft.Web.WebView2.Core.CoreWebView2CapturePreviewImageFormat.Png);
            if (ms is not null) page = BitmapFrame.Create(ms, BitmapCreateOptions.None, BitmapCacheOption.OnLoad);
            else _app.Log.Event("automation_error", ("cmd", "shot"), ("message", "la página no dibujó en 5 s; captura sin página"));
        }

        var dv = new DrawingVisual();
        using (var dc = dv.RenderOpen())
        {
            dc.DrawImage(chrome, new System.Windows.Rect(0, 0, root.ActualWidth, root.ActualHeight));
            if (page is not null)
            {
                var at = Host.TranslatePoint(new Point(0, 0), root);
                dc.DrawImage(page, new System.Windows.Rect(at.X, at.Y, Host.ActualWidth, Host.ActualHeight));
            }
            if (_openMenu is { } menu && _menuAnchor is { } anchor)
            {
                // El menú nunca se abrió: se le aplican los estilos (el tema de la app y lo propio de la ventana), se mide
                // y se dibuja a mano.
                foreach (var theme in Application.Current.Resources.MergedDictionaries.Append(Resources))
                    if (!menu.Resources.MergedDictionaries.Contains(theme)) menu.Resources.MergedDictionaries.Add(theme);
                menu.ApplyTemplate();
                menu.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
                menu.Arrange(new System.Windows.Rect(menu.DesiredSize));
                menu.UpdateLayout();
                var size = menu.DesiredSize;
                var menuShot = new RenderTargetBitmap(W(size.Width), H(size.Height), dpi.PixelsPerInchX, dpi.PixelsPerInchY, PixelFormats.Pbgra32);
                menuShot.Render(menu);
                var at = anchor.TranslatePoint(new Point(0, anchor.ActualHeight), root);
                var x = anchor == MenuButton || anchor == ExtensionsButton || anchor == MeetingPill ? at.X + anchor.ActualWidth - size.Width : at.X;
                x = Math.Clamp(x, 0, Math.Max(0, root.ActualWidth - size.Width));
                dc.DrawImage(menuShot, new System.Windows.Rect(x, at.Y, size.Width, size.Height));
            }
        }
        var final = new RenderTargetBitmap(W(root.ActualWidth), H(root.ActualHeight), dpi.PixelsPerInchX, dpi.PixelsPerInchY, PixelFormats.Pbgra32);
        final.Render(dv);

        var dir = Path.Combine(_app.Paths.Root, "shots");
        Directory.CreateDirectory(dir);
        var encoder = new PngBitmapEncoder();
        encoder.Frames.Add(BitmapFrame.Create(final));
        await using var fs = File.Create(Path.Combine(dir, name + ".png"));
        encoder.Save(fs);
    }
}
