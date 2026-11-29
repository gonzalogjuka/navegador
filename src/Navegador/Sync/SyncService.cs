using System.Diagnostics;
using System.IO;
using System.Net.Http;
using System.Text;
using System.Text.Json;
using System.Windows;
using System.Windows.Threading;
using Navegador.Core.Sync;

namespace Navegador.Sync;

/// <summary>Código para entrar con GitHub: la persona lo escribe en <see cref="VerificationUri"/>.</summary>
public sealed record DeviceCode(string UserCode, string VerificationUri, int ExpiresInSeconds, int IntervalSeconds, string DeviceCodeValue);

/// <summary>
/// Cuenta y sincronización (0.10): favoritos, historial y ajustes viajan entre PCs en un gist secreto de la cuenta de
/// GitHub de la persona, cifrados en la PC con su frase (GitHub no puede leerlos; ver Navegador.Core.Sync). Estado local
/// en sync.json: usuario, gist, salt y fechas a la vista; token y clave derivada protegidos con DPAPI.
/// <para>Cuándo sincroniza: al abrirse la primera ventana normal, ~20 s después de un cambio de favoritos o ajustes, cada
/// 10 minutos (ahí va el historial) y al cerrar si quedó algo sin subir (con tope de 3 s). Nunca con --automation ni en
/// una corrida sólo privada; las ventanas privadas no leen ni escriben estos datos.</para>
/// <para>Todo corre en el hilo de la UI (la red y el cifrado, en el pool): los métodos públicos se pueden llamar desde
/// cualquier hilo y <see cref="Changed"/> se dispara en el de la UI. Los errores quedan en <see cref="LastError"/> y se
/// reintenta en la próxima vuelta: <see cref="SyncNowAsync"/> y <see cref="SetPassphraseAsync"/> nunca tiran excepciones.
/// Entrar (<see cref="BeginSignInAsync"/>, <see cref="CompleteSignInAsync"/>) sí las tira, con el texto en LastError.</para>
/// </summary>
public sealed class SyncService
{
    public const int MinPassphraseLength = 8;
    private static readonly TimeSpan StartupDelay = TimeSpan.FromSeconds(3);
    private static readonly TimeSpan Debounce = TimeSpan.FromSeconds(20);
    private static readonly TimeSpan Period = TimeSpan.FromMinutes(10);
    private static readonly TimeSpan ExitBudget = TimeSpan.FromSeconds(3);
    private static readonly JsonSerializerOptions StateJson = new() { WriteIndented = true };

    private readonly AppServices _app;
    private readonly Dispatcher _ui;
    private readonly GitHubSync _github = new(new HttpClient { Timeout = TimeSpan.FromSeconds(30) });
    private State _state;
    private string? _token;
    private byte[]? _key;
    private DispatcherTimer? _debounce;
    private DispatcherTimer? _periodic;
    private bool _started;
    private Task? _running;
    private bool _again;
    private int _busy;
    /// <summary>Sube con cada cierre de sesión: lo que estaba en vuelo con la sesión anterior se descarta.</summary>
    private int _generation;
    /// <summary>Huella de favoritos y lápidas: si cambian, se sincroniza pronto; si sólo cambió el historial, en la vuelta de 10 minutos.</summary>
    private int _bookmarksFingerprint;
    /// <summary>Huella de todo lo sincronizable tal como quedó en la cuenta en la última vuelta buena (null: todavía ninguna).</summary>
    private int? _syncedFingerprint;

    public SyncService(AppServices app)
    {
        _app = app;
        _ui = Application.Current.Dispatcher;
        _state = LoadState();
        _token = Unprotect(_state.Token) is { } t ? Encoding.UTF8.GetString(t) : null;
        _key = Unprotect(_state.Key) is { Length: SyncCrypto.KeySize } k && _state.Salt is not null ? k : null;
    }

    /// <summary>Hay sesión de GitHub en esta PC.</summary>
    public bool SignedIn => _token is not null;
    /// <summary>Usuario de GitHub.</summary>
    public string? Login => _state.Login;
    /// <summary>Ya se ingresó la frase en esta PC.</summary>
    public bool HasKey => _key is not null;
    /// <summary>La cuenta ya tiene datos de Astro (de otra PC): hay que pedir la frase que se usó, no crear una.</summary>
    public bool RemoteExists => _state.RemoteExists;
    public DateTime? LastSyncUtc => _state.LastSyncUtc;
    /// <summary>Último error, en español para mostrar; null si la última vuelta salió bien.</summary>
    public string? LastError => _state.LastError;
    public bool Busy => _busy > 0;
    /// <summary>Cambió algo de lo de arriba. Siempre en el hilo de la UI.</summary>
    public event Action? Changed;

    private bool CanSync => _started && _token is not null && _key is not null;

    // ---------- Ciclo de vida ----------

    /// <summary>Con la primera ventana normal (AppServices.OpenWindow). Nunca con --automation.</summary>
    public void Start()
    {
        if (!_ui.CheckAccess()) { _ui.Invoke(Start); return; }
        if (_started || _app.AutomationScript is not null) return;
        _started = true;
        _app.Settings.Saved += OnSettingsSaved;
        _debounce = new DispatcherTimer(DispatcherPriority.Background, _ui) { Interval = Debounce };
        _debounce.Tick += (_, _) =>
        {
            _debounce.Stop();
            _ = SyncNowAsync();
        };
        _periodic = new DispatcherTimer(DispatcherPriority.Background, _ui) { Interval = Period };
        _periodic.Tick += (_, _) => { _ = SyncNowAsync(); };
        _periodic.Start();
        _bookmarksFingerprint = BookmarksFingerprint();
        _ = SyncAfterStartupAsync();
    }

    /// <summary>La primera vuelta espera unos segundos: que el arranque de las pestañas no compita con la red.</summary>
    private async Task SyncAfterStartupAsync()
    {
        await Task.Delay(StartupDelay);
        await SyncNowAsync();
    }

    /// <summary>
    /// Al salir de Astro (App.OnExit, en el hilo de la UI): si quedó algo sin subir, una última vuelta con tope de
    /// <see cref="ExitBudget"/>. Si no llega, queda para el próximo arranque; nunca cuelga el cierre.
    /// </summary>
    public void Stop()
    {
        if (!_started) return;
        _started = false;
        _debounce?.Stop();
        _periodic?.Stop();
        _app.Settings.Saved -= OnSettingsSaved;
        if (_token is not { } token || _key is not { } key || _running is { IsCompleted: false }) return;
        if (_syncedFingerprint == FullFingerprint()) return;

        var watch = Stopwatch.StartNew();
        using var cts = new CancellationTokenSource(ExitBudget);
        var (salt, iterations, gistId) = (Convert.FromBase64String(_state.Salt!), _state.Iterations, _state.GistId);
        try
        {
            // La red va en el pool y este hilo espera: lo que mezcla toca los datos acá mismo, en el hilo de la UI.
            var remote = Task.Run(() => _github.FindAsync(token, gistId, cts.Token)).GetAwaiter().GetResult();
            var payload = Decode(remote, key, _state.Salt!, iterations);
            var (upload, fingerprint, changed) = MergeLocal(payload);
            gistId = remote?.GistId;
            if (upload is not null)
            {
                var content = Encode(upload, key, salt, iterations);
                gistId = Task.Run(() => _github.WriteAsync(token, gistId, content, cts.Token)).GetAwaiter().GetResult();
            }
            Succeeded(gistId, fingerprint);
            _app.Log.Event("sync_done", ("where", "exit"), ("ms", watch.ElapsedMilliseconds), ("uploaded", upload is not null),
                ("local_changed", changed));
        }
        catch (Exception ex)
        {
            Fail(ex, "exit");
        }
    }

    // ---------- Cuenta ----------

    /// <summary>Pide a GitHub el código para entrar. La interfaz lo muestra, lo copia y abre la página.</summary>
    public async Task<DeviceCode> BeginSignInAsync()
    {
        if (!_ui.CheckAccess()) return await _ui.InvokeAsync<Task<DeviceCode>>(BeginSignInAsync).Task.Unwrap();
        try
        {
            var c = await Task.Run(() => _github.RequestDeviceCodeAsync(CancellationToken.None));
            SetError(null);
            return new DeviceCode(c.UserCode, c.VerificationUri, c.ExpiresInSeconds, c.IntervalSeconds, c.DeviceCode);
        }
        catch (Exception ex)
        {
            Fail(ex, "sign_in");
            throw;
        }
    }

    /// <summary>
    /// Espera a que la persona autorice el código en GitHub (consulta cada pocos segundos; no abre nada) y deja la
    /// sesión guardada. Si ya había datos de Astro en la cuenta, <see cref="RemoteExists"/> queda en true. Si es la misma
    /// cuenta de antes y la frase de esta PC sigue sirviendo, sincroniza enseguida.
    /// </summary>
    public async Task CompleteSignInAsync(DeviceCode code, CancellationToken ct)
    {
        if (!_ui.CheckAccess()) { await _ui.InvokeAsync<Task>(() => CompleteSignInAsync(code, ct)).Task.Unwrap(); return; }
        try
        {
            var device = new GitHubDeviceCode(code.DeviceCodeValue, code.UserCode, code.VerificationUri, code.ExpiresInSeconds, code.IntervalSeconds);
            var token = await Task.Run(() => _github.WaitForTokenAsync(device, ct), ct);
            var login = await Task.Run(() => _github.GetLoginAsync(token, ct), ct);
            var sameAccount = string.Equals(login, _state.Login, StringComparison.OrdinalIgnoreCase);
            var knownGist = sameAccount ? _state.GistId : null;
            var remote = await Task.Run(() => _github.FindAsync(token, knownGist, ct), ct);

            _generation++;
            if (!sameAccount)
            {
                // Otra cuenta: la frase y el gist de la anterior no sirven.
                _key = null;
                _state = new State();
                _syncedFingerprint = null;
            }
            _token = token;
            _state.Login = login;
            _state.Token = Protect(Encoding.UTF8.GetBytes(token));
            _state.GistId = remote?.GistId;
            _state.RemoteExists = remote is not null;
            _state.LastError = null;
            if (_key is not null && remote is not null && !KeyFits(remote)) ForgetKey();
            SaveState();
            _app.Log.Event("sync_account", ("remote_exists", remote is not null), ("has_key", HasKey));
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested)
        {
            throw;
        }
        catch (Exception ex)
        {
            Fail(ex, "sign_in");
            throw;
        }
        finally
        {
            Changed?.Invoke();
        }
        if (HasKey) _ = SyncNowAsync();
    }

    /// <summary>
    /// Frase de cifrado. Si la cuenta ya tiene datos, tiene que ser la que se usó (false si no abre los datos); si no,
    /// crea la clave (al menos <see cref="MinPassphraseLength"/> caracteres). Después sincroniza. Nunca tira: el motivo
    /// de un false queda en <see cref="LastError"/>.
    /// </summary>
    public async Task<bool> SetPassphraseAsync(string passphrase)
    {
        if (!_ui.CheckAccess()) return await _ui.InvokeAsync<Task<bool>>(() => SetPassphraseAsync(passphrase)).Task.Unwrap();
        if (_token is not { } token)
        {
            SetError("Primero entrá con tu cuenta de GitHub.");
            return false;
        }
        var gen = _generation;
        _busy++;
        Changed?.Invoke();
        try
        {
            var knownGist = _state.GistId;
            var remote = await Task.Run(() => _github.FindAsync(token, knownGist, CancellationToken.None));
            byte[] salt, key;
            int iterations;
            if (remote is not null)
            {
                var envelope = SyncCrypto.Parse(remote.Content);
                (salt, iterations) = (envelope.Salt, envelope.Iterations);
                key = await Task.Run(() => SyncCrypto.DeriveKey(passphrase, envelope.Salt, envelope.Iterations));
                try { await Task.Run(() => SyncCrypto.Open(key, envelope)); }
                catch (SyncKeyException)
                {
                    if (gen == _generation) SetError("La frase no coincide con la que usaste en tu otra PC.");
                    return false;
                }
            }
            else
            {
                if (passphrase.Length < MinPassphraseLength)
                {
                    SetError($"La frase tiene que tener al menos {MinPassphraseLength} caracteres.");
                    return false;
                }
                (salt, iterations) = (SyncCrypto.NewSalt(), SyncCrypto.Iterations);
                key = await Task.Run(() => SyncCrypto.DeriveKey(passphrase, salt, iterations));
            }
            if (gen != _generation) return false; // cerraron la sesión mientras tanto

            _key = key;
            _state.Key = Protect(key);
            _state.Salt = Convert.ToBase64String(salt);
            _state.Iterations = iterations;
            _state.GistId = remote?.GistId;
            _state.RemoteExists = remote is not null;
            _state.LastError = null;
            _syncedFingerprint = null;
            SaveState();
            _app.Log.Event("sync_key_set", ("new_account", remote is null));
        }
        catch (Exception ex)
        {
            if (gen == _generation) Fail(ex, "passphrase");
            return false;
        }
        finally
        {
            _busy--;
            Changed?.Invoke();
        }
        await SyncNowAsync();
        return true;
    }

    /// <summary>Cierra la sesión en esta PC: borra el token y la clave. Los datos de la cuenta quedan.</summary>
    public void SignOut()
    {
        if (!_ui.CheckAccess()) { _ui.Invoke(SignOut); return; }
        _generation++;
        _token = null;
        _key = null;
        _state = new State();
        _syncedFingerprint = null;
        _debounce?.Stop();
        try { File.Delete(_app.Paths.Sync); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            _app.Log.Event("error", ("where", "sync_sign_out"), ("message", ex.Message));
        }
        _app.Log.Event("sync_signed_out");
        Changed?.Invoke();
    }

    // ---------- Sincronización ----------

    /// <summary>Cambió algo local (AppServices.SaveData). Favoritos: se sincroniza en ~20 s; sólo historial: en la vuelta de 10 min.</summary>
    public void NotifyLocalChange()
    {
        if (!_ui.CheckAccess()) { _ui.InvokeAsync(NotifyLocalChange); return; }
        if (!CanSync) return;
        var fingerprint = BookmarksFingerprint();
        if (fingerprint == _bookmarksFingerprint) return;
        _bookmarksFingerprint = fingerprint;
        // Si ya estaba corriendo sigue su cuenta: con cambios seguidos igual sincroniza a los 20 s del primero.
        if (_debounce is { IsEnabled: false }) _debounce.Start();
    }

    private void OnSettingsSaved()
    {
        if (CanSync && _debounce is { IsEnabled: false }) _debounce.Start();
    }

    /// <summary>
    /// Baja lo de la cuenta, lo mezcla con lo de esta PC, guarda y sube lo que haga falta. Si ya hay una vuelta en curso,
    /// se encadena otra al terminar y se espera esa. Nunca tira: los errores quedan en <see cref="LastError"/>.
    /// </summary>
    public Task SyncNowAsync()
    {
        if (!_ui.CheckAccess()) return _ui.InvokeAsync<Task>(SyncNowAsync).Task.Unwrap();
        if (!CanSync) return Task.CompletedTask;
        if (_running is { IsCompleted: false })
        {
            _again = true;
            return _running;
        }
        return _running = RunAsync();
    }

    private async Task RunAsync()
    {
        _busy++;
        Changed?.Invoke();
        try
        {
            do
            {
                _again = false;
                await SyncOnceAsync();
            } while (_again && CanSync);
        }
        finally
        {
            _busy--;
            Changed?.Invoke();
        }
    }

    private async Task SyncOnceAsync()
    {
        var gen = _generation;
        var watch = Stopwatch.StartNew();
        var (token, key, saltText, iterations, gistId) = (_token!, _key!, _state.Salt!, _state.Iterations, _state.GistId);
        try
        {
            var remote = await Task.Run(() => _github.FindAsync(token, gistId, CancellationToken.None));
            var payload = await Task.Run(() => Decode(remote, key, saltText, iterations));
            if (gen != _generation) return;
            var (upload, fingerprint, changed) = MergeLocal(payload);
            gistId = remote?.GistId;
            if (upload is not null)
            {
                var salt = Convert.FromBase64String(saltText);
                var content = await Task.Run(() => Encode(upload, key, salt, iterations));
                gistId = await Task.Run(() => _github.WriteAsync(token, gistId, content, CancellationToken.None));
                if (gen != _generation) return;
            }
            Succeeded(gistId, fingerprint);
            _app.Log.Event("sync_done", ("ms", watch.ElapsedMilliseconds), ("uploaded", upload is not null), ("local_changed", changed),
                ("bookmarks", _app.Data.Bookmarks.Count), ("history", _app.Data.History.Count));
        }
        catch (Exception ex)
        {
            if (gen == _generation) Fail(ex, "sync"); // si cerraron la sesión mientras tanto, el error ya no importa
        }
    }

    /// <summary>Descifra lo de la cuenta (null si todavía no hay). <see cref="SyncKeyException"/> si la frase de esta PC ya no sirve.</summary>
    private static SyncPayload? Decode(GitHubRemote? remote, byte[] key, string salt, int iterations)
    {
        if (remote is null) return null;
        var envelope = SyncCrypto.Parse(remote.Content);
        // Otra PC creó los datos de nuevo (otro salt): la clave guardada es de una frase vieja.
        if (Convert.ToBase64String(envelope.Salt) != salt || envelope.Iterations != iterations) throw new SyncKeyException();
        return SyncPayload.FromUtf8(SyncCrypto.Open(key, envelope));
    }

    private static string Encode(SyncPayload upload, byte[] key, byte[] salt, int iterations) =>
        SyncCrypto.Serialize(SyncCrypto.Seal(key, salt, upload.ToUtf8(), iterations));

    /// <summary>
    /// En el hilo de la UI: mezcla, lleva el resultado a los datos de esta PC y lo guarda. Devuelve lo que hay que subir
    /// (null si la cuenta ya está igual) y la huella de lo que queda.
    /// </summary>
    private (SyncPayload? Upload, int Fingerprint, bool LocalChanged) MergeLocal(SyncPayload? remote)
    {
        var data = _app.Data;
        var settings = _app.Settings;
        var result = SyncMerge.Merge(SyncLocal.From(data, settings), remote, SyncKinds.From(settings), DateTime.UtcNow, Environment.MachineName);
        if (result.LocalChanged)
        {
            result.ApplyTo(data, settings);
            try
            {
                if (result.BookmarksChanged || result.HistoryChanged) data.Save(_app.Paths.Data);
                if (result.Settings is not null) settings.SaveFromSync(_app.Paths.Settings);
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                _app.Log.Event("error", ("where", "sync_save_local"), ("message", ex.Message));
            }
            // Los ajustes se leen en cada uso: los que cambiaron valen desde ya (los del motor, al reiniciar). Los favoritos
            // y el historial nuevos aparecen en la próxima pestaña nueva o navegación.
        }
        _bookmarksFingerprint = BookmarksFingerprint();
        return (result.UploadNeeded ? result.Upload : null, FullFingerprint(), result.LocalChanged);
    }

    private void Succeeded(string? gistId, int fingerprint)
    {
        _syncedFingerprint = fingerprint;
        _state.GistId = gistId;
        _state.RemoteExists = gistId is not null;
        _state.LastSyncUtc = DateTime.UtcNow;
        _state.LastError = null;
        SaveState();
        Changed?.Invoke();
    }

    private void Fail(Exception ex, string where)
    {
        string message;
        switch (ex)
        {
            case GitHubException { Unauthorized: true }:
                _token = null;
                _state.Token = null;
                message = ex.Message;
                break;
            case GitHubException:
                message = ex.Message;
                break;
            case SyncKeyException:
                ForgetKey();
                _state.RemoteExists = true;
                message = "La frase de tu cuenta cambió (o los datos se crearon de nuevo desde otra PC): ingresala otra vez.";
                break;
            case FormatException:
                message = ex.Message;
                break;
            case OperationCanceledException:
                message = "GitHub no respondió a tiempo. Se reintenta solo.";
                break;
            default:
                message = $"No se pudo sincronizar ({ex.GetType().Name}). Se reintenta solo.";
                break;
        }
        _app.Log.Event("sync_error", ("where", where), ("type", ex.GetType().Name), ("message", message));
        SetError(message);
    }

    private void SetError(string? message)
    {
        _state.LastError = message;
        SaveState();
        Changed?.Invoke();
    }

    private void ForgetKey()
    {
        _key = null;
        _state.Key = null;
        _syncedFingerprint = null;
    }

    /// <summary>La clave de esta PC es para el salt de la cuenta (si los datos están dañados, se verá al sincronizar).</summary>
    private bool KeyFits(GitHubRemote remote)
    {
        try
        {
            var envelope = SyncCrypto.Parse(remote.Content);
            return Convert.ToBase64String(envelope.Salt) == _state.Salt && envelope.Iterations == _state.Iterations;
        }
        catch (FormatException)
        {
            return true;
        }
    }

    private int BookmarksFingerprint()
    {
        var h = new HashCode();
        foreach (var b in _app.Data.Bookmarks) h.Add(b);
        foreach (var r in _app.Data.RemovedBookmarks) h.Add(r);
        h.Add(_app.Data.HistoryClearedUtc);
        return h.ToHashCode();
    }

    /// <summary>Todo lo que se sincroniza (y qué tipos están prendidos), para saber al cerrar si quedó algo sin subir.</summary>
    private int FullFingerprint()
    {
        var h = new HashCode();
        h.Add(BookmarksFingerprint());
        foreach (var e in _app.Data.History) h.Add((e.Url, e.Title, e.LastVisitUtc, e.Visits));
        var s = _app.Settings;
        h.Add(s.ToSyncJson().ToJsonString());
        h.Add((s.UpdatedUtc, s.SyncBookmarks, s.SyncHistory, s.SyncSettings));
        return h.ToHashCode();
    }

    // ---------- sync.json ----------

    private sealed class State
    {
        public string? Login { get; set; }
        public string? GistId { get; set; }
        /// <summary>Salt de la cuenta (Base64) y vueltas con que se derivó la clave guardada.</summary>
        public string? Salt { get; set; }
        public int Iterations { get; set; } = SyncCrypto.Iterations;
        public bool RemoteExists { get; set; }
        public DateTime? LastSyncUtc { get; set; }
        public string? LastError { get; set; }
        /// <summary>Token de GitHub, con DPAPI (Base64).</summary>
        public string? Token { get; set; }
        /// <summary>Clave derivada de la frase, con DPAPI (Base64). La frase nunca se guarda.</summary>
        public string? Key { get; set; }
    }

    private State LoadState()
    {
        try
        {
            return File.Exists(_app.Paths.Sync) ? JsonSerializer.Deserialize<State>(File.ReadAllText(_app.Paths.Sync)) ?? new() : new();
        }
        catch (Exception ex) when (ex is JsonException or IOException or UnauthorizedAccessException)
        {
            return new();
        }
    }

    private void SaveState()
    {
        // Sin sesión ni nada que recordar, no se deja sync.json (una PC que nunca usó la cuenta no tiene el archivo).
        if (_token is null && _state.Login is null && !File.Exists(_app.Paths.Sync)) return;
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(_app.Paths.Sync)!);
            var tmp = _app.Paths.Sync + ".tmp";
            File.WriteAllText(tmp, JsonSerializer.Serialize(_state, StateJson));
            File.Move(tmp, _app.Paths.Sync, overwrite: true);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            _app.Log.Event("error", ("where", "sync_save_state"), ("message", ex.Message));
        }
    }

    private static string Protect(byte[] data) => Convert.ToBase64String(Dpapi.Protect(data));

    private static byte[]? Unprotect(string? text)
    {
        if (text is null) return null;
        try { return Dpapi.Unprotect(Convert.FromBase64String(text)); }
        catch (FormatException) { return null; }
    }
}
