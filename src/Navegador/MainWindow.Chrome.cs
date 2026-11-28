using System.Windows;
using System.Windows.Controls;

namespace Navegador;

/// <summary>
/// Barra de título propia (WindowChrome): las pestañas van donde estaba la barra blanca de Windows, con minimizar,
/// maximizar y cerrar a la derecha y el "+" pegado a la última pestaña.
/// </summary>
public partial class MainWindow
{
    /// <summary>Espacio libre que siempre queda a la derecha del "+" para poder arrastrar la ventana.</summary>
    private const double DragSpace = 48;

    private void Minimize_Click(object sender, RoutedEventArgs e) => SystemCommands.MinimizeWindow(this);

    private void Maximize_Click(object sender, RoutedEventArgs e)
    {
        if (WindowState == WindowState.Maximized) SystemCommands.RestoreWindow(this);
        else SystemCommands.MaximizeWindow(this);
    }

    private void CloseWindow_Click(object sender, RoutedEventArgs e) => SystemCommands.CloseWindow(this);

    /// <summary>
    /// Maximizada, Windows deja el borde de redimensionar fuera de la pantalla: sin este margen se cortarían los
    /// botones de la barra y el borde de la página.
    /// </summary>
    private void OnWindowStateChanged(object? sender, EventArgs e)
    {
        var maximized = WindowState == WindowState.Maximized;
        Root.Margin = maximized ? SystemParameters.WindowResizeBorderThickness : default;
        MaximizeButton.Content = maximized ? "\uE923" : "\uE922";
        MaximizeButton.ToolTip = maximized ? "Restaurar" : "Maximizar";
    }

    /// <summary>Las pestañas crecen hasta dejar lugar para el "+" y un poco de barra para arrastrar; después se desplazan.</summary>
    private void TabStrip_SizeChanged(object sender, SizeChangedEventArgs e) =>
        TabScroll.MaxWidth = Math.Max(0, TabStrip.ActualWidth - NewTabButton.ActualWidth - NewTabButton.Margin.Left - DragSpace);

    private void HintClose_Click(object sender, RoutedEventArgs e) => HintBar.Visibility = Visibility.Collapsed;
}
