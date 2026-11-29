using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Threading;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.Wpf;

namespace Navegador;

/// <summary>
/// Motor de repuesto: una vista de WebView2 ya creada y sin página, lista para la próxima pestaña nueva (o la que
/// despierta). Crear una cuesta ~190 ms (mediana del uso real, 466 ms en el peor 5 %); tomar la de repuesto, casi nada.
/// Es una sola, se prepara con la PC libre (1,5 s después del arranque o de usar la anterior) y no tiene página, así que
/// no carga ningún sitio.
/// </summary>
public partial class MainWindow
{
    private static readonly TimeSpan SpareDelay = TimeSpan.FromMilliseconds(1500);
    private WebView2? _spare;
    private bool _spareBusy;

    private WebView2? TakeSpare()
    {
        var spare = _spare;
        _spare = null;
        return spare?.CoreWebView2 is null ? null : spare;
    }

    private async void ScheduleSpare()
    {
        if (!_settings.PrewarmTab || _spareBusy || _spare is not null || _closing || _env is null) return;
        _spareBusy = true;
        try
        {
            await Task.Delay(SpareDelay); // que no compita con la pestaña que se está abriendo
            await Dispatcher.InvokeAsync(() => { }, DispatcherPriority.ApplicationIdle);
            if (_closing || _env is null || _spare is not null || _recovering) return;
            var env = _env;
            var wv = new WebView2 { Margin = Offscreen, DefaultBackgroundColor = DarkPage };
            Host.Children.Add(wv);
            try
            {
                await InitCoreAsync(wv);
                await Dispatcher.InvokeAsync(() => { }, DispatcherPriority.Loaded); // recibe el tamaño real, como las pestañas
            }
            catch (Exception ex) when (ex is COMException or InvalidOperationException or WebView2RuntimeNotFoundException)
            {
                Host.Children.Remove(wv);
                wv.Dispose();
                return;
            }
            if (_closing || env != _env)
            {
                Host.Children.Remove(wv);
                wv.Dispose();
                return;
            }
            wv.Visibility = Visibility.Collapsed;
            wv.Margin = default;
            _spare = wv;
            _log.Event("spare_ready");
        }
        finally
        {
            _spareBusy = false;
        }
    }

    /// <summary>Al cerrar la ventana o al reiniciar el motor, el repuesto se descarta.</summary>
    private void DiscardSpare()
    {
        if (_spare is not { } wv) return;
        _spare = null;
        Host.Children.Remove(wv);
        try { wv.Dispose(); }
        catch (InvalidOperationException) { }
    }
}
