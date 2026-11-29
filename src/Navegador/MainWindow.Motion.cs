using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;

namespace Navegador;

/// <summary>
/// Movimiento de la interfaz, tomado de cómo lo hace unkernel.dev: todo corto (80–220 ms), con salida suave
/// (cubic-bezier(.2,.8,.2,1)), sin bloquear nada mientras corre y sólo mientras hace falta (la barra de carga y el
/// arco de las pestañas no gastan procesador cuando no hay nada cargando). Si en Windows están apagados los efectos
/// de animación (Configuración → Accesibilidad → Efectos visuales), las pestañas y los menús aparecen sin movimiento
/// y la barra de carga queda quieta: como prefers-reduced-motion en la web.
/// </summary>
public partial class MainWindow
{
    private const double TabWidth = 210;
    private static readonly Duration TabInDuration = TimeSpan.FromMilliseconds(200);
    private static readonly Duration TabOutDuration = TimeSpan.FromMilliseconds(130);
    /// <summary>Una carga más rápida que esto no muestra barra ni arco: así no parpadean.</summary>
    private static readonly TimeSpan LoadingDelay = TimeSpan.FromMilliseconds(150);

    private readonly HashSet<BrowserTab> _animateIn = [];
    private readonly HashSet<BrowserTab> _closingTabs = [];
    private bool _loadBarRunning;
    private bool _startupDone;
    private static readonly System.Drawing.Color DarkPage = System.Drawing.Color.FromArgb(0x20, 0x21, 0x24);

    static MainWindow()
    {
        // Todos los menús (⋮, extensiones, candado, el de la pestaña) entran igual: fundido y un 4 % de escala.
        EventManager.RegisterClassHandler(typeof(ContextMenu), ContextMenu.OpenedEvent, new RoutedEventHandler(OnAnyMenuOpened));
    }

    private static void OnAnyMenuOpened(object sender, RoutedEventArgs e)
    {
        if (!Motion.Enabled || sender is not ContextMenu menu) return;
        var scale = new ScaleTransform(0.96, 0.96);
        menu.RenderTransformOrigin = new Point(0.5, 0);
        menu.RenderTransform = scale;
        var grow = new DoubleAnimation(0.96, 1, TimeSpan.FromMilliseconds(180)) { EasingFunction = Motion.Out };
        scale.BeginAnimation(ScaleTransform.ScaleXProperty, grow);
        scale.BeginAnimation(ScaleTransform.ScaleYProperty, grow);
        menu.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(120)) { EasingFunction = Motion.Out });
    }

    // ---------- Pestañas que entran y salen ----------

    /// <summary>Una pestaña nueva crece desde el "+" en vez de aparecer de golpe (las de la sesión restaurada, no).</summary>
    private void Tab_Loaded(object sender, RoutedEventArgs e)
    {
        if (sender is not Border border || border.DataContext is not BrowserTab tab || !_animateIn.Remove(tab)) return;
        border.BeginAnimation(WidthProperty, new DoubleAnimation(0, TabWidth, TabInDuration) { EasingFunction = Motion.Out, FillBehavior = FillBehavior.Stop });
        border.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TabInDuration) { EasingFunction = Motion.Out, FillBehavior = FillBehavior.Stop });
    }

    /// <summary>
    /// La pestaña que se cierra se encoge antes de irse (130 ms). Devuelve false si ya se estaba cerrando: un doble
    /// clic en la ✕ no cierra dos.
    /// </summary>
    private async Task<bool> AnimateTabOutAsync(BrowserTab tab, bool animate)
    {
        if (!_closingTabs.Add(tab)) return false;
        if (animate && Motion.Enabled && TabBorder(tab) is { } border)
        {
            border.IsHitTestVisible = false;
            border.BeginAnimation(WidthProperty, new DoubleAnimation(0, TabOutDuration) { EasingFunction = Motion.Out });
            border.BeginAnimation(OpacityProperty, new DoubleAnimation(0, TabOutDuration) { EasingFunction = Motion.Out });
            await Task.Delay(TabOutDuration.TimeSpan);
        }
        return true;
    }

    private Border? TabBorder(BrowserTab tab) =>
        TabList.ItemContainerGenerator.ContainerFromItem(tab) is DependencyObject c && VisualTreeHelper.GetChildrenCount(c) > 0
            ? VisualTreeHelper.GetChild(c, 0) as Border
            : null;

    // ---------- Barra de carga ----------

    /// <summary>Prende o apaga la barra según la pestaña activa (se llama desde RefreshChrome).</summary>
    private void RefreshLoading()
    {
        var loading = _active?.IsLoading == true;
        if (loading == _loadBarRunning) return;
        _loadBarRunning = loading;
        if (loading) StartLoadBar();
        else
        {
            // Se apaga con un fundido; recién al terminar se frena la franja (si se frena antes, se ve el salto).
            var fade = new DoubleAnimation(0, TimeSpan.FromMilliseconds(220)) { EasingFunction = Motion.Out };
            fade.Completed += (_, _) =>
            {
                if (_loadBarRunning) return; // empezó otra carga mientras se apagaba
                ((TranslateTransform)LoadBar.RenderTransform).BeginAnimation(TranslateTransform.XProperty, null);
            };
            LoadBar.BeginAnimation(OpacityProperty, fade);
        }
    }

    private void StartLoadBar()
    {
        var width = LoadTrack.ActualWidth;
        if (width <= 0) return;
        var move = (TranslateTransform)LoadBar.RenderTransform;
        if (Motion.Enabled)
        {
            // Una franja del 30 % que cruza de punta a punta (inst-slide de unkernel: 1,3 s ease-in-out, sin fin).
            LoadBar.Width = width * 0.3;
            move.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(-LoadBar.Width, width, TimeSpan.FromMilliseconds(1300))
            {
                EasingFunction = Motion.InOut,
                RepeatBehavior = RepeatBehavior.Forever,
            });
        }
        else
        {
            LoadBar.Width = width; // sin animaciones: una línea quieta mientras carga
            move.BeginAnimation(TranslateTransform.XProperty, null);
            move.X = 0;
        }
        LoadBar.BeginAnimation(OpacityProperty, new DoubleAnimation(1, TimeSpan.FromMilliseconds(150)) { BeginTime = LoadingDelay });
    }

    private void LoadTrack_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (_loadBarRunning && e.WidthChanged) StartLoadBar(); // otro ancho: la franja vuelve a calcular el recorrido
    }
}

/// <summary>Curvas y llave general de las animaciones.</summary>
internal static class Motion
{
    /// <summary>Efectos de animación de Windows prendidos y una placa que dibuja con aceleración.</summary>
    public static bool Enabled => SystemParameters.ClientAreaAnimation && (RenderCapability.Tier >> 16) > 0;

    /// <summary>Salida suave: arranca rápido y frena al final (unkernel.dev: cubic-bezier(.2,.8,.2,1)).</summary>
    public static readonly IEasingFunction Out = Freeze(new CubicBezierEase(0.2, 0.8, 0.2, 1));

    /// <summary>Entra y sale suave (Material/Tailwind ease-in-out: cubic-bezier(.4,0,.2,1)).</summary>
    public static readonly IEasingFunction InOut = Freeze(new CubicBezierEase(0.4, 0, 0.2, 1));

    private static IEasingFunction Freeze(CubicBezierEase e)
    {
        e.Freeze();
        return e;
    }
}

/// <summary>cubic-bezier(x1,y1,x2,y2) de CSS como curva de WPF (WPF no la trae).</summary>
internal sealed class CubicBezierEase : EasingFunctionBase
{
    private readonly double _x1, _y1, _x2, _y2;

    public CubicBezierEase() : this(0.25, 0.1, 0.25, 1) { }

    public CubicBezierEase(double x1, double y1, double x2, double y2)
    {
        (_x1, _y1, _x2, _y2) = (x1, y1, x2, y2);
        EasingMode = EasingMode.EaseIn; // EaseIn = la curva tal cual; los otros modos la reflejan
    }

    protected override double EaseInCore(double t)
    {
        if (t <= 0) return 0;
        if (t >= 1) return 1;
        // Buscar u con x(u) = t (Newton y, si no converge, bisección) y devolver y(u).
        var u = t;
        for (var i = 0; i < 8; i++)
        {
            var dx = Bezier(u, _x1, _x2) - t;
            if (Math.Abs(dx) < 1e-6) return Bezier(u, _y1, _y2);
            var d = Derivative(u, _x1, _x2);
            if (Math.Abs(d) < 1e-6) break;
            u -= dx / d;
        }
        double lo = 0, hi = 1;
        u = t;
        for (var i = 0; i < 30; i++)
        {
            var x = Bezier(u, _x1, _x2);
            if (Math.Abs(x - t) < 1e-6) break;
            if (x < t) lo = u; else hi = u;
            u = (lo + hi) / 2;
        }
        return Bezier(u, _y1, _y2);
    }

    private static double Bezier(double u, double p1, double p2)
    {
        var v = 1 - u;
        return 3 * v * v * u * p1 + 3 * v * u * u * p2 + u * u * u;
    }

    private static double Derivative(double u, double p1, double p2)
    {
        var v = 1 - u;
        return 3 * v * v * p1 + 6 * v * u * (p2 - p1) + 3 * u * u * (1 - p2);
    }

    protected override Freezable CreateInstanceCore() => new CubicBezierEase(_x1, _y1, _x2, _y2);
}
