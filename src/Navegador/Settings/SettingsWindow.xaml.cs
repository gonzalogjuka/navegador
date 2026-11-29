using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Navegador.Core;

namespace Navegador;

/// <summary>
/// Ajustes: una sola ventana para toda la app (si ya está abierta se trae al frente). A la izquierda las secciones, a la
/// derecha su contenido, que se arma en código con tarjetas de filas (título, una línea de detalle y el control).
/// Cada cambio se guarda al instante en settings.json; los que valen recién al reiniciar llevan la marca
/// "al reiniciar" y mientras haya alguno pendiente aparece abajo el botón "Reiniciar Astro".
/// </summary>
public partial class SettingsWindow : Window
{
    internal const string GeneralSection = "general";
    internal const string AccountSection = "cuenta";
    internal const string PrivacySection = "privacidad";
    internal const string PerformanceSection = "rendimiento";
    internal const string ExtensionsSection = "extensiones";
    /// <summary>Apartado de la extensión "Traductor de reuniones" (dentro de Extensiones).</summary>
    internal const string TraductorSection = "extensiones/traductor";
    internal const string AiSection = "ia";
    internal const string AdvancedSection = "avanzado";

    private static readonly string[] Sections =
        [GeneralSection, AccountSection, PrivacySection, PerformanceSection, ExtensionsSection, TraductorSection, AiSection, AdvancedSection];

    private static readonly (string Name, string Url)[] SearchEngines =
    [
        ("Google", "https://www.google.com/search?q="),
        ("DuckDuckGo", "https://duckduckgo.com/?q="),
        ("Bing", "https://www.bing.com/search?q="),
        ("Brave Search", "https://search.brave.com/search?q="),
    ];

    private static readonly Brush CardBrush = Frozen(Color.FromRgb(0x20, 0x21, 0x24));
    private static readonly Brush LineBrush = Frozen(Color.FromRgb(0x3C, 0x40, 0x43));
    private static readonly Brush RowHoverBrush = Frozen(Color.FromRgb(0x2D, 0x2E, 0x31));
    private static readonly Brush WarnBrush = Brushes.Orange;
    private static readonly Brush ErrorBrush = Frozen(Color.FromRgb(0xF2, 0x8B, 0x82));

    /// <summary>La ventana abierta, si hay (una sola por app).</summary>
    internal static SettingsWindow? Current { get; private set; }

    private readonly AppServices _app;
    private readonly Settings _settings;
    private string _section = GeneralSection;
    private bool _navigating;
    private bool _closed;

    // Cuenta: el código de GitHub mientras se espera la autorización, y en qué etapa se dibujó la página.
    private Sync.DeviceCode? _deviceCode;
    private CancellationTokenSource? _signInCts;
    private bool _signingIn;
    private string? _accountError;
    private string? _shownStage;

    // IA: error del último Conectar/Desconectar.
    private string? _mcpError;

    private SettingsWindow(AppServices app)
    {
        _app = app;
        _settings = app.Settings;
        InitializeComponent();
        StateChanged += OnWindowStateChanged;
        Activated += OnActivated;
        Closed += OnClosed;
        _app.Sync.Changed += OnSyncChanged;
    }

    /// <summary>Abre Ajustes en la sección pedida (o en la última vista); si ya estaba abierta, la trae al frente.</summary>
    internal static void Open(AppServices app, string? section)
    {
        if (Current is { } open)
        {
            open.Navigate(section ?? open._section);
            open.BringToFront();
            return;
        }
        var w = new SettingsWindow(app);
        if (app.AutomationScript is not null)
        {
            // Prueba automática: como las ventanas de prueba, fuera de la pantalla, sin barra de tareas y sin foco.
            w.ShowActivated = false;
            w.ShowInTaskbar = false;
            w.WindowStartupLocation = WindowStartupLocation.Manual;
            w.Left = -32000;
            w.Top = -32000;
        }
        Current = w;
        w.Navigate(section ?? GeneralSection);
        w.Show();
    }

    internal static void CloseIfOpen() => Current?.Close();

    private void BringToFront()
    {
        if (_app.AutomationScript is not null) return;
        if (WindowState == WindowState.Minimized) WindowState = WindowState.Normal;
        Activate();
    }

    private void OnClosed(object? sender, EventArgs e)
    {
        _closed = true;
        _app.Sync.Changed -= OnSyncChanged;
        _signInCts?.Cancel();
        if (Current == this) Current = null;
    }

    /// <summary>Al volver (p. ej. desde Configuración de Windows) se actualiza el estado de "navegador predeterminado".</summary>
    private void OnActivated(object? sender, EventArgs e)
    {
        if (_section == GeneralSection) Build();
    }

    private void OnSyncChanged()
    {
        if (_closed) return;
        if (_section != AccountSection) { RefreshRestartBar(); return; }
        // Mientras se escribe la frase o se muestra el código no se redibuja (se perdería lo escrito): esas etapas
        // actualizan su propio estado. El resto (sesión, última sincronización, errores) se redibuja.
        var stage = AccountStage();
        if (stage == _shownStage && stage is "pass" or "code") return;
        Build();
    }

    private void OnWindowStateChanged(object? sender, EventArgs e) =>
        Root.Margin = WindowState == WindowState.Maximized ? SystemParameters.WindowResizeBorderThickness : default;

    private void Minimize_Click(object sender, RoutedEventArgs e) => SystemCommands.MinimizeWindow(this);

    private void Close_Click(object sender, RoutedEventArgs e) => Close();

    private void Nav_Checked(object sender, RoutedEventArgs e)
    {
        if (!_navigating && sender is RadioButton { Tag: string section }) Navigate(section);
    }

    private void Navigate(string section)
    {
        _section = Sections.Contains(section) ? section : GeneralSection;
        var top = _section.Split('/')[0];
        _navigating = true;
        foreach (var rb in Nav.Children.OfType<RadioButton>()) rb.IsChecked = (string)rb.Tag == top;
        _navigating = false;
        Build();
        Scroll.ScrollToTop();
    }

    private void Build()
    {
        Page.Children.Clear();
        switch (_section)
        {
            case AccountSection: BuildAccount(); break;
            case PrivacySection: BuildPrivacy(); break;
            case PerformanceSection: BuildPerformance(); break;
            case ExtensionsSection: BuildExtensions(); break;
            case TraductorSection: BuildTraductor(); break;
            case AiSection: BuildAi(); break;
            case AdvancedSection: BuildAdvanced(); break;
            default: BuildGeneral(); break;
        }
        RefreshRestartBar();
    }

    // ---------- General ----------

    private void BuildGeneral()
    {
        Add(PageTitle("General"));
        Add(Heading("Navegador predeterminado"));
        var isDefault = DefaultBrowser.IsDefault();
        Add(Card(isDefault
            ? Row("Astro es tu navegador predeterminado", "Los links de otras apps se abren acá.", Glyph("\uE73E", (Brush)FindResource("AccentBrush")))
            : Row("Astro no es tu navegador predeterminado", "Windows te deja elegirlo en Configuración.",
                Btn("Hacer predeterminado", MakeDefault, primary: true))));

        Add(Heading("Buscador"));
        var rows = new List<UIElement>();
        var known = false;
        foreach (var (name, url) in SearchEngines)
        {
            var on = string.Equals(_settings.SearchUrl, url, StringComparison.OrdinalIgnoreCase);
            known |= on;
            var rb = new RadioButton { Style = (Style)FindResource("ChoiceRow"), GroupName = "engine", Content = name, IsChecked = on };
            var u = url;
            rb.Checked += (_, _) =>
            {
                if (_navigating) return;
                _settings.SearchUrl = u;
                Save();
            };
            rows.Add(rb);
        }
        var customBox = new TextBox
        {
            Text = known ? "" : _settings.SearchUrl, IsEnabled = !known, Margin = new Thickness(48, 0, 16, 4),
            ToolTip = "Lo que buscás se agrega al final de la dirección",
        };
        var customError = Note("", ErrorBrush);
        customError.Margin = new Thickness(48, 0, 16, 10);
        customError.Visibility = Visibility.Collapsed;
        var custom = new RadioButton
        {
            Style = (Style)FindResource("ChoiceRow"), GroupName = "engine", Content = "Otro (una dirección que termine en ?q= o similar)",
            IsChecked = !known,
        };
        custom.Checked += (_, _) =>
        {
            customBox.IsEnabled = true;
            customBox.Focus();
        };
        void CommitCustom()
        {
            var text = customBox.Text.Trim();
            if (text.Length == 0) return;
            if (Uri.TryCreate(text, UriKind.Absolute, out var u) && u.Scheme is "https" or "http")
            {
                customError.Visibility = Visibility.Collapsed;
                if (text == _settings.SearchUrl) return;
                _settings.SearchUrl = text;
                Save();
            }
            else
            {
                customError.Text = "Tiene que ser una dirección https://… (la búsqueda se agrega al final).";
                customError.Visibility = Visibility.Visible;
            }
        }
        customBox.LostKeyboardFocus += (_, _) => CommitCustom();
        customBox.KeyDown += (_, e) => { if (e.Key == Key.Enter) CommitCustom(); };
        var customPanel = new StackPanel();
        customPanel.Children.Add(custom);
        customPanel.Children.Add(customBox);
        customPanel.Children.Add(customError);
        rows.Add(customPanel);
        Add(Card([.. rows]));
    }

    private void MakeDefault()
    {
        if (Environment.ProcessPath is not { } exe) return;
        DefaultBrowser.Register(exe);
        _app.Log.Event("default_browser_registered");
        Process.Start(new ProcessStartInfo(DefaultBrowser.SettingsUri) { UseShellExecute = true });
    }

    // ---------- Cuenta y sincronización ----------

    /// <summary>out: sin sesión · code: esperando que autorice en GitHub · pass: falta la frase · ready: todo listo.</summary>
    private string AccountStage()
    {
        var sync = _app.Sync;
        if (!sync.SignedIn) return _deviceCode is null ? "out" : "code";
        return sync.HasKey ? "ready" : "pass";
    }

    private void BuildAccount()
    {
        var sync = _app.Sync;
        _shownStage = AccountStage();
        Add(PageTitle("Cuenta y sincronización"));
        Add(Paragraph("Llevá tus favoritos, tu historial y tus ajustes a otra PC con tu cuenta de GitHub. Se cifran en esta PC " +
                      "con una frase tuya: ni GitHub ni nadie más puede leerlos."));

        switch (_shownStage)
        {
            case "out":
                Add(Card(Row("Entrar con GitHub", "Tus datos quedan en un Gist secreto de tu cuenta.",
                    Btn(_signingIn ? "Conectando…" : "Entrar con GitHub", BeginSignIn, primary: true, enabled: !_signingIn))));
                break;
            case "code":
                BuildDeviceCode(_deviceCode!);
                break;
            case "pass":
                Add(Card(Row($"Conectado como {sync.Login}", null, Btn("Cerrar sesión", SignOut, danger: true))));
                BuildPassphrase(sync.RemoteExists);
                break;
            default:
                BuildSyncReady();
                break;
        }
        var error = _accountError ?? (_shownStage == "pass" ? null : sync.LastError);
        if (error is not null) Add(Note(error, ErrorBrush));
    }

    private void BuildDeviceCode(Sync.DeviceCode code)
    {
        var panel = new StackPanel { Margin = new Thickness(16, 16, 16, 16) };
        panel.Children.Add(new TextBlock { Text = "Escribí este código en GitHub:", Foreground = (Brush)FindResource("MutedBrush") });
        panel.Children.Add(new TextBlock
        {
            Text = code.UserCode, FontSize = 32, FontWeight = FontWeights.SemiBold, FontFamily = new FontFamily("Consolas"),
            Margin = new Thickness(0, 8, 0, 14),
        });
        var buttons = new StackPanel { Orientation = Orientation.Horizontal };
        buttons.Children.Add(Btn("Copiar y abrir GitHub", () => CopyAndOpen(code), primary: true));
        var cancel = Btn("Cancelar", () => _signInCts?.Cancel());
        cancel.Margin = new Thickness(10, 0, 0, 0);
        buttons.Children.Add(cancel);
        panel.Children.Add(buttons);
        panel.Children.Add(Note($"Esperando que autorices en GitHub… El código vence en {Math.Max(1, code.ExpiresInSeconds / 60)} minutos.",
            (Brush)FindResource("MutedBrush")));
        Add(Card(panel));
    }

    private void BuildPassphrase(bool remoteExists)
    {
        Add(Heading(remoteExists ? "Tu frase" : "Creá una frase"));
        var panel = new StackPanel { Margin = new Thickness(16, 14, 16, 16) };
        panel.Children.Add(new TextBlock
        {
            Text = remoteExists
                ? "Tu cuenta ya tiene datos de otra PC. Escribí la frase que usaste ahí."
                : "Con esta frase se cifran tus datos. GitHub no la ve y no se puede recuperar: si la olvidás, los datos de la cuenta se pierden.",
            TextWrapping = TextWrapping.Wrap, Foreground = (Brush)FindResource("MutedBrush"), Margin = new Thickness(0, 0, 0, 12),
        });
        var first = new PasswordBox { Margin = new Thickness(0, 0, 0, 8), ToolTip = remoteExists ? "Tu frase" : "Frase nueva (8 caracteres o más)" };
        panel.Children.Add(first);
        PasswordBox? second = null;
        if (!remoteExists)
        {
            second = new PasswordBox { Margin = new Thickness(0, 0, 0, 8), ToolTip = "Repetila" };
            panel.Children.Add(Note("Repetila:", (Brush)FindResource("MutedBrush")));
            panel.Children.Add(second);
        }
        var error = Note("", ErrorBrush);
        error.Visibility = Visibility.Collapsed;
        panel.Children.Add(error);
        var submit = Btn(remoteExists ? "Continuar" : "Guardar frase", () => { }, primary: true);
        submit.HorizontalAlignment = HorizontalAlignment.Left;
        submit.Margin = new Thickness(0, 6, 0, 0);
        submit.Click += async (_, _) => await SubmitPassphraseAsync(first, second, error, submit);
        void EnterSubmits(object s, KeyEventArgs e) { if (e.Key == Key.Enter && submit.IsEnabled) submit.RaiseEvent(new RoutedEventArgs(Button.ClickEvent)); }
        first.KeyDown += EnterSubmits;
        if (second is not null) second.KeyDown += EnterSubmits;
        panel.Children.Add(submit);
        Add(Card(panel));
        _ = Dispatcher.InvokeAsync(() => first.Focus(), System.Windows.Threading.DispatcherPriority.Input);
    }

    private async Task SubmitPassphraseAsync(PasswordBox first, PasswordBox? second, TextBlock error, Button submit)
    {
        void Show(string text)
        {
            error.Text = text;
            error.Visibility = Visibility.Visible;
        }
        var pass = first.Password;
        if (second is not null)
        {
            if (pass.Length < 8) { Show("Usá al menos 8 caracteres."); return; }
            if (pass != second.Password) { Show("Las dos frases no coinciden."); return; }
        }
        else if (pass.Length == 0) return;

        submit.IsEnabled = false;
        error.Visibility = Visibility.Collapsed;
        bool ok;
        try { ok = await _app.Sync.SetPassphraseAsync(pass); }
        catch (Exception ex) // frontera de la interfaz: cualquier falla de red o de cifrado se muestra, no tira la ventana
        {
            _app.Log.Event("error", ("where", "sync_passphrase"), ("message", ex.Message));
            ok = false;
        }
        if (_closed) return;
        if (ok)
        {
            Build();
            return;
        }
        Show(_app.Sync.LastError ?? "La frase no coincide con la de tu cuenta.");
        submit.IsEnabled = true;
        first.Clear();
        second?.Clear();
        first.Focus();
    }

    private void BuildSyncReady()
    {
        var sync = _app.Sync;
        var status = sync.Busy ? "Sincronizando…"
            : sync.LastSyncUtc is { } at ? $"Última sincronización: {Ago(at)}" : "Todavía no se sincronizó.";
        Add(Card(Row($"Conectado como {sync.Login}", status,
            Btn("Sincronizar ahora", SyncNow, primary: true, enabled: !sync.Busy))));

        Add(Heading("Qué se sincroniza"));
        Add(Card(
            Row("Favoritos", null, Switch(_settings.SyncBookmarks, v => { _settings.SyncBookmarks = v; Save(); })),
            Row("Historial", null, Switch(_settings.SyncHistory, v => { _settings.SyncHistory = v; Save(); })),
            Row("Ajustes", "Los propios de esta PC (memoria, API local, motor) no viajan.",
                Switch(_settings.SyncSettings, v => { _settings.SyncSettings = v; Save(); }))));

        Add(Card(Row("Cerrar sesión", "Se borran la sesión y la frase de esta PC. Tus datos quedan en tu cuenta.",
            Btn("Cerrar sesión", SignOut, danger: true))));
    }

    private async void BeginSignIn()
    {
        _accountError = null;
        _signingIn = true;
        Build();
        try
        {
            var code = await _app.Sync.BeginSignInAsync();
            if (_closed) return;
            _deviceCode = code;
            _signInCts = new CancellationTokenSource();
            Build();
            try
            {
                await _app.Sync.CompleteSignInAsync(code, _signInCts.Token);
                _app.Log.Event("sync_signed_in");
                if (!_closed) BringToFront(); // la autorización fue en el navegador: Ajustes vuelve adelante para pedir la frase
            }
            catch (OperationCanceledException) { }
        }
        catch (Exception ex) // frontera de la interfaz: red caída, código vencido o rechazado
        {
            _accountError = _app.Sync.LastError ?? "No se pudo entrar con GitHub. Probá de nuevo.";
            _app.Log.Event("error", ("where", "sync_sign_in"), ("message", ex.Message));
        }
        finally
        {
            _deviceCode = null;
            _signInCts?.Dispose();
            _signInCts = null;
            _signingIn = false;
            if (!_closed && _section == AccountSection) Build();
        }
    }

    /// <summary>Copia el código y abre la página de GitHub en una pestaña nueva de la ventana normal (o en el navegador del sistema).</summary>
    private void CopyAndOpen(Sync.DeviceCode code)
    {
        try { Clipboard.SetText(code.UserCode); }
        catch (System.Runtime.InteropServices.COMException) { } // portapapeles ocupado: el código igual está a la vista
        if (!Uri.TryCreate(code.VerificationUri, UriKind.Absolute, out var uri) || uri.Scheme != Uri.UriSchemeHttps) return;
        if (Application.Current.Windows.OfType<MainWindow>().LastOrDefault(m => !m.IsPrivate) is { } w)
            w.OpenFromOutside(uri.AbsoluteUri, bringToFront: _app.AutomationScript is null);
        else if (_app.AutomationScript is null)
            Process.Start(new ProcessStartInfo(uri.AbsoluteUri) { UseShellExecute = true });
    }

    private async void SyncNow()
    {
        try { await _app.Sync.SyncNowAsync(); }
        catch (Exception ex) // el error ya queda en LastError; esto sólo evita que tire la ventana
        {
            _app.Log.Event("error", ("where", "sync_now"), ("message", ex.Message));
        }
        if (!_closed && _section == AccountSection) Build();
    }

    private void SignOut()
    {
        if (_app.AutomationScript is null && MessageBox.Show(this,
                "Se borran la sesión y la frase de esta PC. Tus datos quedan en tu cuenta de GitHub.",
                "Cerrar sesión", MessageBoxButton.OKCancel, MessageBoxImage.Question) != MessageBoxResult.OK) return;
        _app.Sync.SignOut();
        _accountError = null;
        Build();
    }

    private static string Ago(DateTime utc)
    {
        var ago = DateTime.UtcNow - utc;
        if (ago < TimeSpan.FromMinutes(1)) return "recién";
        if (ago < TimeSpan.FromHours(1)) return $"hace {(int)ago.TotalMinutes} min";
        if (ago < TimeSpan.FromDays(1)) return $"hace {(int)ago.TotalHours} h";
        return utc.ToLocalTime().ToString("dd/MM HH:mm");
    }

    // ---------- Privacidad y seguridad ----------

    private void BuildPrivacy()
    {
        Add(PageTitle("Privacidad y seguridad"));
        Add(Card(
            Row("Bloquear rastreadores", "Publicidad y rastreo. Vale para las pestañas que abras desde ahora.",
                Switch(_settings.BlockingEnabled, v => { _settings.BlockingEnabled = v; Save(); })),
            Row("HTTPS primero", "Prueba la versión segura de cada sitio y vuelve a http sólo si no hay otra.",
                Switch(_settings.HttpsFirst, v => { _settings.HttpsFirst = v; Save(); })),
            Row("Bloquear notificaciones", "Los sitios no pueden pedirte permiso para mandarte avisos.",
                Switch(_settings.BlockNotifications, v => { _settings.BlockNotifications = v; Save(); }))));

        Add(Heading("Sitios sin bloqueo"));
        if (_settings.AllowSites.Count == 0)
            Add(Card(Row("Ninguno", "Se agregan con el escudo de la barra de direcciones.", null)));
        else
            Add(Card([.. _settings.AllowSites.Order(StringComparer.OrdinalIgnoreCase).Select(host => Row(host, null, Btn("Quitar", () =>
            {
                _settings.AllowSites.RemoveAll(h => h.Equals(host, StringComparison.OrdinalIgnoreCase));
                Save();
                Build();
            })))]));

        Add(Heading("Datos de navegación"));
        var main = NormalWindow();
        Add(Card(Row("Borrar datos de navegación", "Historial, cookies, caché y datos de los sitios. Los favoritos y las pestañas quedan.",
            Btn("Borrar…", async () => { if (NormalWindow() is { } w) await w.ClearBrowsingDataAsync(confirm: true, owner: this); },
                danger: true, enabled: main is not null))));
    }

    // ---------- Rendimiento ----------

    private void BuildPerformance()
    {
        Add(PageTitle("Rendimiento"));
        Add(Card(
            Row("Tope de memoria", "Pasado el tope se descartan pestañas de fondo, de a una.",
                Number(_settings.RamBudgetMb, 128, 65536, "MB", v => _settings.RamBudgetMb = v)),
            Row("Dormir pestañas de fondo", "Tras ese rato sin usarla. Dormida no usa procesador.",
                Number(_settings.SuspendAfterSeconds, 1, 86400, "s", v => _settings.SuspendAfterSeconds = v)),
            Row("Descartar pestañas sin usar", "Descartada no usa memoria; al volver se recarga.",
                Number(_settings.DiscardAfterMinutes, 1, 1440, "min", v => _settings.DiscardAfterMinutes = v)),
            Row("Motor de repuesto", "Pestañas nuevas al instante, a cambio de la memoria de una vista vacía.",
                Switch(_settings.PrewarmTab, v => { _settings.PrewarmTab = v; Save(); }))));
    }

    // ---------- Extensiones ----------

    private void BuildExtensions()
    {
        Add(PageTitle("Extensiones"));
        Add(Card(ExtensionRow("Traductor de reuniones", "Español → inglés en Meet, Teams y Zoom", _settings.TraductorReuniones,
            SetTraductor, TraductorSection)));
    }

    /// <summary>Fila de una extensión: el interruptor la prende o apaga; el resto de la fila abre su apartado.</summary>
    private Border ExtensionRow(string name, string detail, bool on, Action<bool> toggle, string section)
    {
        var grid = new Grid();
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.Children.Add(TextStack(name, detail));
        var sw = Switch(on, toggle);
        Grid.SetColumn(sw, 1);
        grid.Children.Add(sw);
        var chevron = Glyph("\uE76C", (Brush)FindResource("MutedBrush"));
        chevron.Margin = new Thickness(16, 0, 0, 0);
        Grid.SetColumn(chevron, 2);
        grid.Children.Add(chevron);
        var row = new Border { Padding = new Thickness(16, 12, 16, 12), Background = Brushes.Transparent, Cursor = Cursors.Hand, Child = grid, ToolTip = "Opciones" };
        row.MouseEnter += (_, _) => row.Background = RowHoverBrush;
        row.MouseLeave += (_, _) => row.Background = Brushes.Transparent;
        row.MouseLeftButtonUp += (_, _) => Navigate(section);
        return row;
    }

    private void BuildTraductor()
    {
        var back = new Button { Style = (Style)FindResource("FlatButton"), HorizontalAlignment = HorizontalAlignment.Left, Margin = new Thickness(-8, 0, 0, 8) };
        var backContent = new StackPanel { Orientation = Orientation.Horizontal };
        backContent.Children.Add(new TextBlock { Text = "\uE72B", FontFamily = (FontFamily)FindResource("Icons"), FontSize = 12, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 8, 0) });
        backContent.Children.Add(new TextBlock { Text = "Extensiones", VerticalAlignment = VerticalAlignment.Center });
        back.Content = backContent;
        back.Click += (_, _) => Navigate(ExtensionsSection);
        Add(back);
        Add(PageTitle("Traductor de reuniones"));
        Add(Paragraph("Hablás en español y en la reunión se escucha en inglés. Todo en esta PC."));

        var s = _settings;
        Add(Card(Row("Activada", "Apagada, ninguna pestaña entra en modo reunión.", Switch(s.TraductorReuniones, SetTraductor))));
        if (!s.TraductorReuniones) return;

        Add(Heading("Cuándo"));
        Add(Card(Row("Prender sola en reuniones", "En Meet, Teams, Zoom, Whereby y Jitsi. Si no, desde el botón de extensiones.",
            Switch(s.AutoMeeting, v => { s.AutoMeeting = v; Save(); }))));

        Add(Heading("Traducción"));
        Add(Card(
            Row("Traductor incorporado", "Apagado va tu voz original, salvo que conectes otra app de traducción.",
                Switch(s.VozEnabled, v => { s.VozEnabled = v; Save(); Build(); })),
            Row("Voz natural", "Suena a una persona. ~190 MB más en la reunión y 60 MB de descarga la primera vez.",
                Switch(s.VozNatural, v => { s.VozNatural = v; Save(); }), enabled: s.VozEnabled),
            Row("Intérprete", "Dice lo que querés decir, no palabra por palabra. ~1,1 GB más en la reunión y 940 MB de descarga la primera vez.",
                Switch(s.VozInterprete, v => { s.VozInterprete = v; Save(); Build(); }), enabled: s.VozEnabled)));

        Add(Heading("Contexto y notas"));
        Add(Card(
            Row("Escuchar a los demás", "Le da contexto al intérprete. No sale de esta PC.",
                Switch(s.VozEscucha, v => { s.VozEscucha = v; Save(); }), enabled: s.VozEnabled && s.VozInterprete),
            Row("Aprender términos", "Nombres propios y siglas que usás, nunca frases.",
                Switch(s.VozAprende, v => { s.VozAprende = v; Save(); }), enabled: s.VozEnabled),
            Row("Anotar expresiones", "Al terminar cada reunión, en la carpeta voz-reuniones. Nunca la conversación.",
                Switch(s.VozExpresiones, v => { s.VozExpresiones = v; Save(); }), enabled: s.VozEnabled)));
        Add(Note("Los cambios de traducción valen desde la próxima reunión. Las ventanas privadas nunca aprenden ni anotan.",
            (Brush)FindResource("MutedBrush")));
        if (!Meeting.VozTranslator.Available)
            Add(Note("Esta copia de Astro no trae el traductor incorporado: podés conectar una app de traducción por la API local.", WarnBrush));
    }

    /// <summary>Prende o apaga la extensión con la lógica de la ventana (apagarla saca de reunión a todas las pestañas).</summary>
    private void SetTraductor(bool on)
    {
        var w = NormalWindow() ?? Application.Current.Windows.OfType<MainWindow>().FirstOrDefault();
        if (w is not null) w.SetTraductorEnabled(on);
        else
        {
            _settings.TraductorReuniones = on;
            Save();
        }
        Build();
    }

    // ---------- IA y apps conectadas ----------

    private void BuildAi()
    {
        Add(PageTitle("IA y apps conectadas"));
        Add(Paragraph("Claude, Cursor y otras IAs pueden usar Astro: ver y abrir pestañas, leer páginas y manejar tus favoritos. " +
                      "Cada app pide permiso la primera vez. Las ventanas privadas nunca se ven."));

        var api = _app.Api;
        Add(Card(Row("API local", api is not null ? $"Encendida en esta PC (puerto {api.Port})." : "Apagada: ninguna app ni IA puede usar Astro.",
            Switch(_settings.ApiEnabled, v => { _settings.ApiEnabled = v; Save(); }), restart: true)));

        Add(Heading("Conectar una IA"));
        var exe = Mcp.McpRegistration.ServerExePath;
        if (exe is null) Add(Note("Falta mcp\\navegador-mcp.exe junto a Astro: reinstalalo para conectar IAs.", WarnBrush));
        IReadOnlyList<Mcp.McpClient> clients;
        try { clients = Mcp.McpRegistration.Detect(); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            clients = [];
            Add(Note($"No se pudieron revisar las IAs de esta PC: {ex.Message}", ErrorBrush));
        }
        if (clients.Count > 0)
            Add(Card([.. clients.Select(c => Row(c.Name,
                c.Registered ? $"Conectada. Si estaba abierta, reiniciá {c.Name}." : c.Detected ? "Instalada en esta PC." : "No está instalada.",
                c.Registered
                    ? Btn("Desconectar", () => ChangeMcp(c, register: false))
                    : Btn("Conectar", () => ChangeMcp(c, register: true), primary: true, enabled: c.Detected && exe is not null)))]));
        if (!_settings.ApiEnabled) Add(Note("Con la API local apagada, las IAs conectadas no pueden usar Astro.", WarnBrush));
        if (_mcpError is not null) Add(Note(_mcpError, ErrorBrush));

        Add(Heading("Apps con permiso"));
        var count = api?.GrantCount ?? 0;
        Add(Card(Row(api is null ? "La API local está apagada" : count switch { 0 => "Ninguna app con permiso", 1 => "1 app con permiso", _ => $"{count} apps con permiso" },
            "Olvidarlas las desconecta; la próxima vez vuelven a pedir permiso.",
            Btn("Olvidar apps…", ForgetApps, danger: true, enabled: count > 0))));
    }

    private void ChangeMcp(Mcp.McpClient client, bool register)
    {
        _mcpError = null;
        try
        {
            if (register) Mcp.McpRegistration.Register(client);
            else Mcp.McpRegistration.Unregister(client);
            _app.Log.Event(register ? "mcp_registered" : "mcp_unregistered", ("client", client.Id));
        }
        catch (Exception ex) when (ex is InvalidOperationException or InvalidDataException or IOException or UnauthorizedAccessException)
        {
            _mcpError = $"{client.Name}: {ex.Message}";
        }
        Build();
    }

    private void ForgetApps()
    {
        (NormalWindow() ?? Application.Current.Windows.OfType<MainWindow>().FirstOrDefault())?.ForgetApps(this);
        Build();
    }

    // ---------- Avanzado ----------

    private void BuildAdvanced()
    {
        Add(PageTitle("Avanzado"));
        var args = new TextBox { Text = _settings.BrowserArguments, Margin = new Thickness(16, 0, 16, 14), FontFamily = new FontFamily("Consolas") };
        void CommitArgs()
        {
            var text = args.Text.Trim();
            if (text == _settings.BrowserArguments) return;
            _settings.BrowserArguments = text;
            Save();
        }
        args.LostKeyboardFocus += (_, _) => CommitArgs();
        args.KeyDown += (_, e) => { if (e.Key == Key.Enter) CommitArgs(); };
        var argsPanel = new StackPanel();
        argsPanel.Children.Add(Row("Argumentos del motor", "Opciones de Chromium para WebView2. Si no sabés qué son, dejalas como están.", null, restart: true));
        argsPanel.Children.Add(args);
        Add(Card(argsPanel));

        Add(Card(
            Row("Carpeta de datos", "Ajustes, favoritos, historial y registros.",
                Btn("Abrir", () => Process.Start(new ProcessStartInfo("explorer.exe", $"\"{_app.Paths.Root}\"") { UseShellExecute = false }))),
            Row("settings.json", "Los ajustes en texto, para editarlos a mano.",
                Btn("Abrir", () => Process.Start(new ProcessStartInfo("notepad.exe", $"\"{_app.Paths.Settings}\"") { UseShellExecute = false })))));

        Add(Card(Row("Restablecer ajustes", "Todo vuelve a como vino. Los favoritos, el historial y la sesión de la cuenta no se tocan.",
            Btn("Restablecer…", ResetSettings, danger: true))));
    }

    private void ResetSettings()
    {
        if (_app.AutomationScript is null && MessageBox.Show(this,
                "Todos los ajustes vuelven a como vinieron, también los sitios sin bloqueo.",
                "Restablecer ajustes", MessageBoxButton.OKCancel, MessageBoxImage.Warning, MessageBoxResult.Cancel) != MessageBoxResult.OK) return;
        _settings.ResetToDefaults();
        Save();
        _app.Log.Event("settings_reset");
        Build();
    }

    // ---------- Guardar y reiniciar ----------

    /// <summary>Guarda al instante; la sincronización se entera sola (Settings.Saved).</summary>
    private void Save()
    {
        try { _settings.Save(_app.Paths.Settings); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            _app.Log.Event("error", ("where", "save_settings"), ("message", ex.Message));
        }
        RefreshRestartBar();
    }

    /// <summary>Hay algo que vale recién al reiniciar: la API local o los argumentos del motor distintos de los del arranque.</summary>
    private bool RestartPending =>
        _settings.ApiEnabled != (_app.Api is not null)
        || (MainWindow.EngineArguments is { } started && started != _settings.BrowserArguments);

    private void RefreshRestartBar() => RestartBar.Visibility = RestartPending ? Visibility.Visible : Visibility.Collapsed;

    /// <summary>
    /// Cierra Astro y lo vuelve a abrir con las mismas pestañas. Una sola instancia: la nueva arranca recién cuando
    /// terminó este proceso (lo espera un PowerShell oculto), así no le pasa el pedido a la que se está cerrando.
    /// </summary>
    private void Restart_Click(object sender, RoutedEventArgs e)
    {
        if (_app.AutomationScript is not null || Environment.ProcessPath is not { } exe) return;
        if (Application.Current.Windows.OfType<MainWindow>().Any(w => w.IsPrivate) && MessageBox.Show(this,
                "Las ventanas privadas se cierran y no vuelven.", "Reiniciar Astro", MessageBoxButton.OKCancel,
                MessageBoxImage.Question) != MessageBoxResult.OK) return;
        static string Quote(string s) => "'" + s.Replace("'", "''") + "'";
        var relaunch = $"Wait-Process -Id {Environment.ProcessId} -ErrorAction SilentlyContinue; " +
                       $"Start-Process -FilePath {Quote(exe)} -ArgumentList {Quote($"--data-dir \"{_app.Paths.Root}\"")}";
        try
        {
            Process.Start(new ProcessStartInfo("powershell.exe")
            {
                ArgumentList = { "-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", relaunch },
                UseShellExecute = false, CreateNoWindow = true,
            });
        }
        catch (System.ComponentModel.Win32Exception ex)
        {
            _app.Log.Event("error", ("where", "restart"), ("message", ex.Message));
            MessageBox.Show(this, "No se pudo reiniciar solo. Cerrá Astro y volvé a abrirlo.", "Astro", MessageBoxButton.OK, MessageBoxImage.Warning);
            return;
        }
        _app.Log.Event("restart_requested");
        // Cerrar las ventanas guarda la sesión; con la última se cierra también esta y termina la app.
        foreach (var w in Application.Current.Windows.OfType<MainWindow>().ToList()) w.Close();
    }

    private static MainWindow? NormalWindow() =>
        Application.Current.Windows.OfType<MainWindow>().FirstOrDefault(m => m.IsActive && !m.IsPrivate)
        ?? Application.Current.Windows.OfType<MainWindow>().FirstOrDefault(m => !m.IsPrivate);

    // ---------- Captura para las pruebas (--automation) ----------

    /// <summary>Dibuja la ventana (aunque esté fuera de la pantalla) y la guarda como PNG.</summary>
    internal async Task ShotAsync(string path)
    {
        await Task.Delay(300);
        UpdateLayout();
        var root = (FrameworkElement)Content;
        var dpi = VisualTreeHelper.GetDpi(this);
        var bitmap = new RenderTargetBitmap((int)Math.Ceiling(root.ActualWidth * dpi.DpiScaleX), (int)Math.Ceiling(root.ActualHeight * dpi.DpiScaleY),
            dpi.PixelsPerInchX, dpi.PixelsPerInchY, PixelFormats.Pbgra32);
        bitmap.Render(root);
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        var encoder = new PngBitmapEncoder();
        encoder.Frames.Add(BitmapFrame.Create(bitmap));
        await using var fs = File.Create(path);
        encoder.Save(fs);
    }

    // ---------- Piezas de la página ----------

    private void Add(UIElement element) => Page.Children.Add(element);

    private static Brush Frozen(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }

    private static TextBlock PageTitle(string text) =>
        new() { Text = text, FontSize = 22, FontWeight = FontWeights.SemiBold, Margin = new Thickness(0, 0, 0, 14) };

    private TextBlock Heading(string text) => new()
    {
        Text = text, FontSize = 12, FontWeight = FontWeights.SemiBold, Foreground = (Brush)FindResource("MutedBrush"),
        Margin = new Thickness(4, 18, 0, 8),
    };

    private TextBlock Paragraph(string text) => new()
    {
        Text = text, TextWrapping = TextWrapping.Wrap, Foreground = (Brush)FindResource("MutedBrush"), Margin = new Thickness(0, 0, 0, 14),
        LineHeight = 19,
    };

    private static TextBlock Note(string text, Brush color) => new()
    {
        Text = text, TextWrapping = TextWrapping.Wrap, Foreground = color, FontSize = 12, Margin = new Thickness(4, 8, 0, 4),
    };

    private TextBlock Glyph(string glyph, Brush color) => new()
    {
        Text = glyph, FontFamily = (FontFamily)FindResource("Icons"), FontSize = 14, Foreground = color,
        VerticalAlignment = VerticalAlignment.Center,
    };

    /// <summary>Tarjeta: las filas una debajo de otra, separadas por una línea fina.</summary>
    private static Border Card(params UIElement[] rows)
    {
        var stack = new StackPanel();
        for (var i = 0; i < rows.Length; i++)
        {
            if (i > 0) stack.Children.Add(new Border { Height = 1, Background = LineBrush, Margin = new Thickness(16, 0, 16, 0) });
            stack.Children.Add(rows[i]);
        }
        return new Border { Background = CardBrush, CornerRadius = new CornerRadius(8), Margin = new Thickness(0, 0, 0, 10), Child = stack };
    }

    /// <summary>Título (con la marca "al reiniciar" si corresponde) y una línea de detalle.</summary>
    private StackPanel TextStack(string title, string? detail, bool restart = false)
    {
        var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        var head = new WrapPanel();
        head.Children.Add(new TextBlock { Text = title, FontSize = 14, VerticalAlignment = VerticalAlignment.Center });
        if (restart)
            head.Children.Add(new Border
            {
                Background = Frozen(Color.FromRgb(0x3D, 0x2E, 0x12)), CornerRadius = new CornerRadius(8), Padding = new Thickness(7, 1, 7, 2),
                Margin = new Thickness(8, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center,
                Child = new TextBlock { Text = "al reiniciar", FontSize = 11, Foreground = WarnBrush },
            });
        text.Children.Add(head);
        if (detail is not null)
            text.Children.Add(new TextBlock
            {
                Text = detail, FontSize = 12, Foreground = (Brush)FindResource("MutedBrush"), TextWrapping = TextWrapping.Wrap,
                Margin = new Thickness(0, 2, 0, 0),
            });
        return text;
    }

    /// <summary>Fila: texto a la izquierda y el control (interruptor, botón, número) a la derecha.</summary>
    private Grid Row(string title, string? detail, FrameworkElement? control, bool restart = false, bool enabled = true)
    {
        var grid = new Grid { Margin = new Thickness(16, 12, 16, 12) };
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var text = TextStack(title, detail, restart);
        if (!enabled) text.Opacity = 0.5;
        grid.Children.Add(text);
        if (control is not null)
        {
            control.Margin = new Thickness(20, 0, 0, 0);
            control.VerticalAlignment = VerticalAlignment.Center;
            control.IsEnabled = control.IsEnabled && enabled;
            Grid.SetColumn(control, 1);
            grid.Children.Add(control);
        }
        return grid;
    }

    private CheckBox Switch(bool on, Action<bool> changed)
    {
        var sw = new CheckBox { Style = (Style)FindResource("ToggleSwitch"), IsChecked = on };
        sw.Click += (_, _) => changed(sw.IsChecked == true);
        return sw;
    }

    private Button Btn(string text, Action onClick, bool primary = false, bool danger = false, bool enabled = true)
    {
        var style = primary ? "PrimaryButton" : danger ? "DangerButton" : "SecondaryButton";
        var b = new Button { Content = text, Style = (Style)FindResource(style), IsEnabled = enabled };
        b.Click += (_, _) => onClick();
        return b;
    }

    /// <summary>Número con su unidad: se guarda al salir del campo o con Enter; fuera de rango vuelve al valor anterior.</summary>
    private StackPanel Number(int value, int min, int max, string unit, Action<int> set)
    {
        var box = new TextBox { Text = value.ToString(), Width = 80, TextAlignment = TextAlignment.Right };
        var current = value;
        void Commit()
        {
            if (int.TryParse(box.Text.Trim(), out var v) && v >= min && v <= max)
            {
                if (v == current) return;
                current = v;
                set(v);
                Save();
            }
            box.Text = current.ToString();
        }
        box.LostKeyboardFocus += (_, _) => Commit();
        box.KeyDown += (_, e) => { if (e.Key == Key.Enter) Commit(); };
        box.ToolTip = $"De {min} a {max} {unit}";
        var panel = new StackPanel { Orientation = Orientation.Horizontal };
        panel.Children.Add(box);
        panel.Children.Add(new TextBlock
        {
            Text = unit, Foreground = (Brush)FindResource("MutedBrush"), VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(8, 0, 0, 0), Width = 28,
        });
        return panel;
    }
}
