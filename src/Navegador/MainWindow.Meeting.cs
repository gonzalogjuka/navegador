using System.IO;
using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using Microsoft.Web.WebView2.Core;
using Navegador.Core;

namespace Navegador;

/// <summary>
/// Modo reunión (fase 6.1): en la pestaña donde se activa, la página recibe un micrófono virtual (Meeting/virtual-mic.js)
/// que mezcla la voz original y la traducida que manda el traductor conectado al <see cref="Meeting.MeetingHub"/>.
/// Es la única pestaña con canal página→app (IsWebMessageEnabled): se habilita al activar y se apaga al desactivar,
/// y del canal sólo se aceptan los mensajes del script. Activar o desactivar recarga la página (el canal y el script
/// se aplican a partir del próximo documento): conviene activarlo antes de entrar a la reunión.
/// </summary>
public partial class MainWindow
{
    private const int MaxMicMessageChars = 64 * 1024;
    private static readonly string VirtualMicScript = LoadResource("virtual-mic.js");

    private static string LoadResource(string name)
    {
        using var s = typeof(MainWindow).Assembly.GetManifestResourceStream(name)
            ?? throw new InvalidOperationException($"Falta el recurso {name}");
        using var r = new StreamReader(s);
        return r.ReadToEnd();
    }

    private async Task SetMeetingAsync(BrowserTab tab, bool on)
    {
        if (tab.Core is not { } core || on == tab.InMeeting) return;
        if (on && !_settings.TraductorReuniones) return; // la extensión está apagada: ni el botón ni la API la prenden
        if (on)
        {
            if (tab.InternalPage is not null) return; // nueva pestaña, historial: no hay reunión
            await EnterMeetingAsync(tab, core, auto: false);
        }
        else
        {
            LeaveMeeting(tab, core);
        }
        _log.Event(on ? "meeting_on" : "meeting_off", ("tab_id", tab.Id), ("host", BrowserTab.HostOf(tab.Url)));
        core.Reload();
        RefreshMeeting();
    }

    /// <summary>Pone la pestaña en modo reunión para el próximo documento (no recarga).</summary>
    private async Task EnterMeetingAsync(BrowserTab tab, CoreWebView2 core, bool auto)
    {
        core.Settings.IsWebMessageEnabled = true;
        tab.MeetingHandler = (_, e) => OnMeetingMessage(tab, e);
        core.WebMessageReceived += tab.MeetingHandler;
        tab.MeetingScriptId = await core.AddScriptToExecuteOnDocumentCreatedAsync(VirtualMicScript);
        tab.InMeeting = true;
        tab.MeetingAuto = auto;
        _app.Meetings.Join(this, tab);
        if (_settings.VozEnabled) _app.Voz.Start(); // empieza a preparar la traducción ya, antes de que hables
    }

    /// <summary>
    /// Modo reunión automático (fase 7.2): la pestaña va a un sitio de reuniones. Se cancela esa navegación, se prende
    /// el modo y se vuelve a navegar a la misma dirección: la página carga ya con el micrófono virtual, sin recargar.
    /// </summary>
    private async Task AutoMeetingThenNavigateAsync(BrowserTab tab, CoreWebView2 core, string uri)
    {
        await EnterMeetingAsync(tab, core, auto: true);
        _log.Event("meeting_auto", ("tab_id", tab.Id), ("host", BrowserTab.HostOf(uri)));
        core.Navigate(uri);
        RefreshMeeting();
    }

    /// <summary>Saca la pestaña del modo reunión sin recargar (también al cerrarla o al perder su WebView).</summary>
    private void LeaveMeeting(BrowserTab tab, CoreWebView2? core)
    {
        if (!tab.InMeeting) return;
        tab.InMeeting = false;
        tab.MeetingAuto = false;
        tab.MeetingMicLive = false;
        _app.Meetings.Leave(tab);
        if (_app.Meetings.SessionCount == 0) _app.Voz.StopSoon();
        if (core is null) return;
        try
        {
            if (tab.MeetingScriptId is { } id) core.RemoveScriptToExecuteOnDocumentCreated(id);
            if (tab.MeetingHandler is { } h) core.WebMessageReceived -= h;
            core.Settings.IsWebMessageEnabled = false;
        }
        catch (Exception ex) when (ex is InvalidOperationException or System.Runtime.InteropServices.COMException) { }
        tab.MeetingScriptId = null;
        tab.MeetingHandler = null;
    }

    private void OnMeetingMessage(BrowserTab tab, CoreWebView2WebMessageReceivedEventArgs e)
    {
        if (!tab.InMeeting) return;
        try
        {
            var json = e.WebMessageAsJson;
            if (json.Length > MaxMicMessageChars) return;
            using var doc = JsonDocument.Parse(json);
            var m = doc.RootElement;
            if (m.ValueKind != JsonValueKind.Object || !m.TryGetProperty("t", out var type)) return;
            switch (type.GetString())
            {
                case "mic":
                    if (m.GetProperty("rate").GetInt32() != 16000) return;
                    _app.Meetings.MicAudio(tab, Convert.FromBase64String(m.GetProperty("pcm").GetString() ?? ""));
                    break;
                case "remote":
                    if (m.GetProperty("rate").GetInt32() != 16000) return;
                    _app.Meetings.RemoteAudio(tab, Convert.FromBase64String(m.GetProperty("pcm").GetString() ?? ""));
                    break;
                case "ready":
                    SendMeetingMode(tab);
                    break;
                case "mic-started":
                    tab.MeetingMicLive = true;
                    _log.Event("meeting_mic", ("tab_id", tab.Id), ("live", true));
                    _app.Meetings.Notify();
                    break;
                case "mic-stopped":
                    tab.MeetingMicLive = false;
                    _log.Event("meeting_mic", ("tab_id", tab.Id), ("live", false), ("chunks", tab.MeetingMicChunks));
                    _app.Meetings.Notify();
                    break;
                case "state":
                    _app.Log.Event("meeting_state", ("tab_id", tab.Id), ("state", json), ("mic_chunks", tab.MeetingMicChunks),
                        ("play_chunks", tab.MeetingPlayChunks));
                    break;
                case "error":
                    _log.Event("meeting_error", ("tab_id", tab.Id), ("message", m.GetProperty("message").GetString()));
                    break;
            }
        }
        catch (Exception ex) when (ex is JsonException or FormatException or KeyNotFoundException or InvalidOperationException
                                       or ArgumentException)
        {
            // Mensaje mal formado (lo podría mandar la propia página): se ignora.
        }
    }

    private void SendMeetingMode(BrowserTab tab)
    {
        if (!tab.InMeeting || tab.Core is not { } core) return;
        var mix = MeetingMix.For(tab.MeetingVoice, _app.Meetings.TranslatorConnected);
        try
        {
            core.PostWebMessageAsJson(JsonSerializer.Serialize(new
            {
                t = "mode", original = mix.Original, translated = mix.Translated, capture = mix.Capture,
                // Escuchar a los demás: sólo para el traductor incorporado (su intérprete lo usa de contexto).
                listen = mix.Capture && _app.Settings.VozEscucha && _app.Settings.VozInterprete && _app.Meetings.BuiltInConnected,
            }));
        }
        catch (Exception ex) when (ex is InvalidOperationException or System.Runtime.InteropServices.COMException) { }
    }

    /// <summary>Voz traducida que llega del traductor: va al micrófono virtual de la pestaña.</summary>
    internal void PlayTranslated(BrowserTab tab, byte[] pcm, int sampleRate)
    {
        if (!tab.InMeeting || tab.Core is not { } core) return;
        tab.MeetingPlayChunks++;
        try
        {
            core.PostWebMessageAsJson(JsonSerializer.Serialize(new { t = "play", rate = sampleRate, pcm = Convert.ToBase64String(pcm) }));
        }
        catch (Exception ex) when (ex is InvalidOperationException or System.Runtime.InteropServices.COMException) { }
    }

    private void OnMeetingsChanged()
    {
        foreach (var t in _tabs.Where(t => t.InMeeting)) SendMeetingMode(t);
        RefreshMeeting();
    }

    private void SetMeetingVoice(BrowserTab tab, MeetingVoice voice)
    {
        tab.MeetingVoice = voice;
        _log.Event("meeting_voice", ("tab_id", tab.Id), ("voice", voice.ToString()));
        _app.Meetings.Notify(); // refresca la mezcla de las pestañas y le avisa al traductor
    }

    // ---------- Interfaz: la extensión "Traductor de reuniones" (botón de extensiones de la barra) ----------

    private static readonly Brush MeetingOnBrush = new SolidColorBrush(Color.FromRgb(0x8A, 0xB4, 0xF8));
    private static readonly Brush MeetingWarnBrush = Brushes.Orange;

    private void RefreshMeeting()
    {
        var tab = _active;
        var inMeeting = tab?.InMeeting == true;
        // El botón de extensiones se pinta del color "activo" mientras esta pestaña tiene el micrófono virtual.
        if (inMeeting) ExtensionsButton.Foreground = MeetingOnBrush;
        else ExtensionsButton.ClearValue(ForegroundProperty);
        ExtensionsButton.ToolTip = inMeeting
            ? "Extensiones · Traductor de reuniones activo en esta pestaña"
            : "Extensiones";

        // Píldora de la barra: estado corto de la reunión de esta pestaña (o de la que haya en otra); el detalle, al pasar el mouse.
        var meeting = inMeeting ? tab : _tabs.FirstOrDefault(t => t.InMeeting);
        if (meeting is null)
        {
            MeetingPill.Visibility = Visibility.Collapsed;
            return;
        }
        var mix = MeetingMix.For(meeting.MeetingVoice, _app.Meetings.TranslatorConnected);
        var where = meeting == tab ? "" : $" en «{meeting.Title}»";
        string text, label;
        if (!_app.Meetings.TranslatorConnected && _app.Voz.Status is { } preparing)
        {
            text = $"Reunión{where}: {preparing} · mientras, va tu voz original";
            label = "preparando traducción";
        }
        else if (!_app.Meetings.TranslatorConnected)
        {
            text = mix.TranslatorMissing
                ? $"Reunión{where}: sin traductor conectado, va tu voz original"
                : $"Reunión{where}: sin traductor, va tu voz original";
            label = "tu voz original";
        }
        else if (mix.Translated == 0)
        {
            text = $"Reunión{where}: va tu voz original ({_app.Meetings.Translator!.Name} conectado)";
            label = "tu voz original";
        }
        else
        {
            text = $"Reunión{where}: traduciendo con {_app.Meetings.Translator!.Name}";
            label = "traduciendo";
        }
        if (!meeting.MeetingMicLive) text += " · la página todavía no tomó el micrófono";
        MeetingText.Text = (meeting == tab ? "● Reunión · " : "● Reunión en otra pestaña · ") + label;
        MeetingText.Foreground = mix.TranslatorMissing ? MeetingWarnBrush : MeetingOnBrush;
        MeetingPill.ToolTip = text + "\nClic: lo que escuchan los demás";
        MeetingPill.Visibility = Visibility.Visible;
    }

    private void Extensions_Click(object sender, RoutedEventArgs e) => ShowExtensionsMenu();

    private void ShowExtensionsMenu() => ShowToolbarMenu(BuildExtensionsMenu(_active), ExtensionsButton);

    private void MeetingPill_Click(object sender, RoutedEventArgs e) => ShowMeetingMenu();

    /// <summary>Menú de la píldora de la reunión: para la pestaña en reunión de esta ventana (la activa, o la que sea).</summary>
    private void ShowMeetingMenu()
    {
        var meeting = _active is { InMeeting: true } active ? active : _tabs.FirstOrDefault(t => t.InMeeting);
        if (meeting is not null) ShowToolbarMenu(BuildMeetingMenu(meeting), MeetingPill);
    }

    private void ShowToolbarMenu(ContextMenu menu, FrameworkElement anchor)
    {
        menu.PlacementTarget = anchor;
        menu.Placement = System.Windows.Controls.Primitives.PlacementMode.Bottom;
        if (_app.AutomationScript is not null)
        {
            // Prueba automática: el menú no se abre (Windows lo traería al borde de la pantalla); se dibuja en la captura.
            _openMenu = menu;
            _menuAnchor = anchor;
            return;
        }
        menu.IsOpen = true;
    }

    private MenuItem MenuLabel(string text) => new()
    {
        Header = text, FontSize = 11, FontWeight = FontWeights.SemiBold, Foreground = (Brush)FindResource("MutedBrush"),
        IsHitTestVisible = false, Focusable = false,
    };

    /// <summary>
    /// Panel de extensiones: una fila por extensión (nombre, un detalle corto y su interruptor) y, debajo, sólo la
    /// acción que importa en esta pestaña. Las opciones de cada extensión viven en su apartado de Ajustes: clic en la
    /// fila (fuera del interruptor) lo abre.
    /// </summary>
    private ContextMenu BuildExtensionsMenu(BrowserTab? tab)
    {
        var menu = new ContextMenu();
        menu.Items.Add(MenuLabel("EXTENSIONES"));

        var enabled = _settings.TraductorReuniones;
        var toggle = new CheckBox
        {
            Style = (Style)FindResource("ToggleSwitch"), IsChecked = enabled, Margin = new Thickness(20, 0, 0, 0),
            ToolTip = "Prender o apagar la extensión",
        };
        var row = new Grid { MinWidth = 290 };
        row.ColumnDefinitions.Add(new ColumnDefinition());
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var text = new StackPanel { Margin = new Thickness(0, 2, 0, 2) };
        text.Children.Add(new TextBlock { Text = "Traductor de reuniones", FontWeight = FontWeights.SemiBold });
        text.Children.Add(new TextBlock
        {
            Text = "Español → inglés en Meet, Teams y Zoom", FontSize = 12, Foreground = (Brush)FindResource("MutedBrush"),
        });
        row.Children.Add(text);
        Grid.SetColumn(toggle, 1);
        row.Children.Add(toggle);
        var extension = new MenuItem { Header = row, ToolTip = "Opciones del traductor" };
        extension.Click += (_, _) => OpenSettings(SettingsWindow.TraductorSection);
        menu.Items.Add(extension);

        // La acción de esta pestaña: sólo con la extensión prendida. El interruptor la muestra u oculta sin cerrar el panel.
        var actionSeparator = new Separator();
        var inMeeting = tab is { InMeeting: true };
        var action = new MenuItem
        {
            Header = inMeeting ? "Dejar de traducir" : "Traducir esta reunión",
            IsEnabled = inMeeting || tab is { InternalPage: null, Core: not null },
            ToolTip = inMeeting ? "Recarga la página" : "Recarga la página: mejor antes de entrar a la reunión",
        };
        ToolTipService.SetShowOnDisabled(action, true);
        action.Click += async (_, _) => { if (tab is not null) await SetMeetingAsync(tab, !inMeeting); };
        void ShowAction(bool on) =>
            actionSeparator.Visibility = action.Visibility = on ? Visibility.Visible : Visibility.Collapsed;
        ShowAction(enabled);
        toggle.Click += (_, _) =>
        {
            var on = toggle.IsChecked == true;
            SetTraductorEnabled(on);
            ShowAction(on);
        };
        menu.Items.Add(actionSeparator);
        menu.Items.Add(action);

        menu.Items.Add(new Separator());
        var manage = new MenuItem { Header = "Administrar extensiones" };
        manage.Click += (_, _) => OpenSettings(SettingsWindow.ExtensionsSection);
        menu.Items.Add(manage);
        return menu;
    }

    /// <summary>Menú de la píldora de la reunión: qué voz escuchan los demás y dejar de traducir.</summary>
    private ContextMenu BuildMeetingMenu(BrowserTab tab)
    {
        var menu = new ContextMenu();
        menu.Items.Add(MenuLabel("LO QUE ESCUCHAN LOS DEMÁS"));
        foreach (var (voice, label) in new[]
                 {
                     (MeetingVoice.Auto, "Automático: traducida si hay traductor"),
                     (MeetingVoice.Translated, "Sólo la traducida"),
                     (MeetingVoice.Both, "Traducida con tu voz de fondo"),
                     (MeetingVoice.Original, "Sólo tu voz original"),
                 })
        {
            var v = voice;
            var item = new MenuItem { Header = label, IsCheckable = true, IsChecked = tab.MeetingVoice == v };
            item.Click += (_, _) => SetMeetingVoice(tab, v);
            menu.Items.Add(item);
        }
        menu.Items.Add(new Separator());
        var off = new MenuItem { Header = "Dejar de traducir", ToolTip = "Recarga la página" };
        off.Click += async (_, _) => await SetMeetingAsync(tab, false);
        menu.Items.Add(off);
        var options = new MenuItem { Header = "Opciones del traductor" };
        options.Click += (_, _) => OpenSettings(SettingsWindow.TraductorSection);
        menu.Items.Add(options);
        return menu;
    }

    /// <summary>Prende o apaga la extensión en todas las ventanas; apagarla saca del modo reunión a las pestañas que lo tengan.</summary>
    internal void SetTraductorEnabled(bool on)
    {
        _settings.TraductorReuniones = on;
        _settings.Save(_app.Paths.Settings);
        _log.Event("extension_traductor", ("enabled", on));
        if (on) return;
        foreach (var w in Application.Current.Windows.OfType<MainWindow>())
            foreach (var t in w._tabs.Where(t => t.InMeeting).ToList())
                _ = w.SetMeetingAsync(t, false);
    }
}
