using System.Text.Json;

namespace Navegador;

/// <summary>Lo que la API (Api/ApiMethods.cs) puede pedirle a una ventana. Siempre en el hilo de la interfaz.</summary>
public partial class MainWindow
{
    internal IReadOnlyList<BrowserTab> Tabs => _tabs;
    internal BrowserTab? ActiveTab => _active;

    /// <summary>Texto visible de la página (innerText del documento principal), o null si no contesta en 3 s.</summary>
    internal async Task<string?> ReadPageTextAsync(BrowserTab tab)
    {
        if (tab.Core is not { } core) return null;
        var script = core.ExecuteScriptAsync("document.body ? document.body.innerText : ''");
        if (await Task.WhenAny(script, Task.Delay(3000)) != script) return null;
        try { return JsonSerializer.Deserialize<string>(await script); }
        catch (JsonException) { return null; }
    }

    internal async Task<BrowserTab> OpenForApiAsync(string url)
    {
        var tab = await NewTabAsync(url);
        await ActivateAsync(tab);
        _log.Event("api_open", ("tab_id", tab.Id), ("host", BrowserTab.HostOf(url)));
        return tab;
    }

    internal Task ActivateForApiAsync(BrowserTab tab) => ActivateAsync(tab);

    internal Task SetMeetingForApiAsync(BrowserTab tab, bool on) => SetMeetingAsync(tab, on);

    internal Task CloseForApiAsync(BrowserTab tab)
    {
        _log.Event("api_close", ("tab_id", tab.Id));
        return CloseTabAsync(tab, animate: false);
    }

    internal void NavigateForApi(BrowserTab tab, string url)
    {
        _log.Event("api_navigate", ("tab_id", tab.Id), ("host", BrowserTab.HostOf(url)));
        Navigate(tab, url);
    }

    /// <summary>Atrás (o adelante) en el historial de la pestaña. false si no hay adónde ir.</summary>
    internal bool GoForApi(BrowserTab tab, bool back)
    {
        if (tab.Core is not { } core || !(back ? core.CanGoBack : core.CanGoForward)) return false;
        if (back) core.GoBack();
        else core.GoForward();
        return true;
    }

    internal void ReloadForApi(BrowserTab tab)
    {
        if (tab.InternalPage is not null) Navigate(tab, tab.Url); // las páginas propias se vuelven a armar
        else tab.Core?.Reload();
    }

    /// <summary>Cambiaron los favoritos: se rearman las páginas propias abiertas (nueva pestaña, historial) y la estrella.</summary>
    internal void RefreshDataForApi()
    {
        foreach (var t in _tabs.Where(t => t.InternalPage is not null && t.Core is not null)) Navigate(t, t.Url);
        RefreshChrome();
    }
}
