using System.Net;
using System.Text;
using System.Text.Json.Nodes;
using Navegador.Core;
using Navegador.Core.Sync;

namespace Navegador.Tests;

public class SyncCryptoTests
{
    // Vector fijo (lo usa también el port a Rust, rust/astro-core/src/sync):
    //   frase      "correcto caballo batería grapa" (UTF-8)
    //   salt       bytes 00..0f      → "AAECAwQFBgcICQoLDA0ODw=="
    //   nonce      bytes f0..fb      → "8PHy8/T19vf4+fr7"
    //   iter       600000
    //   clave      68ed78862075d0d85aa40b030d1ba95ce55a8c36050851856c53ccfa8833ebd4
    //   texto      VectorPlaintext (exacto, UTF-8)
    //   archivo    VectorEnvelope (astro-sync.json exacto)
    // Verificado también con Python (hashlib.pbkdf2_hmac + cryptography AESGCM).
    private const string VectorPhrase = "correcto caballo batería grapa";
    private const string VectorKeyHex = "68ed78862075d0d85aa40b030d1ba95ce55a8c36050851856c53ccfa8833ebd4";
    private const string VectorPlaintext =
        """{"updatedUtc":"2026-11-29T12:00:00Z","device":"PC-PRUEBA","bookmarks":[{"url":"https://a.com/","title":"A","addedUtc":"2026-11-29T10:00:00Z"}],"removedBookmarks":[{"url":"https://b.com/","removedUtc":"2026-11-28T10:00:00.5Z"}],"history":[{"url":"https://a.com/","title":"A","lastVisitUtc":"2026-11-29T11:00:00Z","visits":3}],"settings":{"SearchUrl":"https://duckduckgo.com/?q="},"settingsUpdatedUtc":"2026-11-29T09:00:00Z","historyClearedUtc":null}""";
    private const string VectorEnvelope =
        """{"format":"astro-sync","v":1,"kdf":{"alg":"PBKDF2-SHA256","iter":600000,"salt":"AAECAwQFBgcICQoLDA0ODw=="},"nonce":"8PHy8/T19vf4+fr7","data":"FujreeB0Q5jcre8QGjmhA6ttXXDpmW2PKJAnJtSNDJ//ttC/0+vw0tSQRp3ddyV4eMbJBjt26yYBr8KYgFhMGVr/+EyeRSKBytj8pYpI22tu9i7912/hSVYd5pvDgFytLjrBTG7pdNZWHNi531Fz/BtxKayvLaqy4rlwdV8zreuR0hm3u1x/tn5NoYm9tWA458oiuYC4Ocwgp0gTKOJbzcUuddoKf3BvbdfudFmeu1FPDkAgsl4g3AeHvA4YO96u6e/MmbC6SFz7Py5zxOeRevEXYICHQBcYHOPrbfeSqyZQs56VAtSGE7ZGTyP5zsLc0RMAvnQD4sHyaQK/ibaTHHyuiEzrwzmWdQbDVgou+/Y0oJOBgDII/gOQbVuVQuuNX3MqbXdw65z5C+4bbTpXTCpqdgayNAniFkJ/SYZx/RkG9ClEgYXRbAsh8iLARY4EPmDAUr2uWsS8vtRhEXj+92rSJeHxz7iMtjl/qMjQNCCvRadOVDOd5/MoSa5ZoyZraczyUxxT+6kM36yxUABIR2X2zWRQrUc0wxHxNDwulu2xCItTNjU3hNSEb93OpXwiRg4Cd6ZqEZTLwEsnFhQg7uzQ/hkwdT0cxGTWZT7HumI="}""";

    private static byte[] Range(int from, int count) => Enumerable.Range(from, count).Select(i => (byte)i).ToArray();

    [Fact]
    public void Fixed_vector_matches_byte_for_byte()
    {
        var salt = Range(0x00, 16);
        var nonce = Range(0xF0, 12);
        var key = SyncCrypto.DeriveKey(VectorPhrase, salt);
        Assert.Equal(VectorKeyHex, Convert.ToHexString(key).ToLowerInvariant());

        var sealedJson = SyncCrypto.Serialize(SyncCrypto.Seal(key, salt, Encoding.UTF8.GetBytes(VectorPlaintext), nonce: nonce));
        Assert.Equal(VectorEnvelope, sealedJson);
        Assert.Equal(VectorPlaintext, Encoding.UTF8.GetString(SyncCrypto.Open(key, SyncCrypto.Parse(VectorEnvelope))));
    }

    [Fact]
    public void Short_vector_shared_with_the_rust_port()
    {
        // frase "frase de prueba", salt bytes 0..15, nonce bytes 100..111, texto {"hola":"mundo"} (calculado con Python).
        const string expected =
            """{"format":"astro-sync","v":1,"kdf":{"alg":"PBKDF2-SHA256","iter":600000,"salt":"AAECAwQFBgcICQoLDA0ODw=="},"nonce":"ZGVmZ2hpamtsbW5v","data":"my0MhC374474jchFvQ/H+5LhErDrn4ZXQUViz7UdFCU="}""";
        var salt = Range(0, 16);
        var key = SyncCrypto.DeriveKey("frase de prueba", salt);
        Assert.Equal(expected, SyncCrypto.Serialize(SyncCrypto.Seal(key, salt, """{"hola":"mundo"}"""u8.ToArray(), nonce: Range(100, 12))));
    }

    [Fact]
    public void Payload_serializes_exactly_like_the_vector()
    {
        var p = new SyncPayload
        {
            UpdatedUtc = new DateTime(2026, 11, 29, 12, 0, 0, DateTimeKind.Utc),
            Device = "PC-PRUEBA",
            Bookmarks = [new Bookmark("https://a.com/", "A", new DateTime(2026, 11, 29, 10, 0, 0, DateTimeKind.Utc))],
            RemovedBookmarks = [new RemovedBookmark("https://b.com/", new DateTime(2026, 11, 28, 10, 0, 0, 500, DateTimeKind.Utc))],
            History = [new HistoryEntry { Url = "https://a.com/", Title = "A", LastVisitUtc = new DateTime(2026, 11, 29, 11, 0, 0, DateTimeKind.Utc), Visits = 3 }],
            Settings = new JsonObject { ["SearchUrl"] = "https://duckduckgo.com/?q=" },
            SettingsUpdatedUtc = new DateTime(2026, 11, 29, 9, 0, 0, DateTimeKind.Utc),
        };
        Assert.Equal(VectorPlaintext, Encoding.UTF8.GetString(p.ToUtf8()));

        var back = SyncPayload.FromUtf8(Encoding.UTF8.GetBytes(VectorPlaintext));
        Assert.True(SyncPayload.SameContent(p, back));
        Assert.Equal(DateTimeKind.Utc, back.UpdatedUtc.Kind);
        Assert.Equal(500, back.RemovedBookmarks[0].RemovedUtc.Millisecond);
    }

    [Fact]
    public void Roundtrip_with_random_nonce_and_wrong_phrase_fails()
    {
        // 100.000 vueltas: el mínimo que acepta un sobre (más rápido que las 600.000 de verdad).
        const int iterations = 100_000;
        var salt = SyncCrypto.NewSalt();
        var key = SyncCrypto.DeriveKey("una frase larga de prueba", salt, iterations);
        var plain = Encoding.UTF8.GetBytes("""{"hola":"ñandú +/="}""");
        var a = SyncCrypto.Seal(key, salt, plain, iterations);
        var b = SyncCrypto.Seal(key, salt, plain, iterations);
        Assert.NotEqual(a.Nonce, b.Nonce);

        var parsed = SyncCrypto.Parse(SyncCrypto.Serialize(a));
        Assert.Equal(iterations, parsed.Iterations);
        Assert.Equal(salt, parsed.Salt);
        Assert.Equal(plain, SyncCrypto.Open(key, parsed));

        var wrong = SyncCrypto.DeriveKey("otra frase larga de prueba", salt, iterations);
        Assert.Throws<SyncKeyException>(() => SyncCrypto.Open(wrong, parsed));

        var tampered = parsed with { Data = parsed.Data.ToArray() };
        tampered.Data[0] ^= 1;
        Assert.Throws<SyncKeyException>(() => SyncCrypto.Open(key, tampered));
    }

    [Theory]
    [InlineData("""{"format":"otra-cosa","v":1,"kdf":{"alg":"PBKDF2-SHA256","iter":600000,"salt":"AAECAwQFBgcICQoLDA0ODw=="},"nonce":"8PHy8/T19vf4+fr7","data":"AAAAAAAAAAAAAAAAAAAAAA=="}""")]
    [InlineData("""{"format":"astro-sync","v":2,"kdf":{"alg":"PBKDF2-SHA256","iter":600000,"salt":"AAECAwQFBgcICQoLDA0ODw=="},"nonce":"8PHy8/T19vf4+fr7","data":"AAAAAAAAAAAAAAAAAAAAAA=="}""")]
    [InlineData("""{"format":"astro-sync","v":1,"kdf":{"alg":"scrypt","iter":600000,"salt":"AAECAwQFBgcICQoLDA0ODw=="},"nonce":"8PHy8/T19vf4+fr7","data":"AAAAAAAAAAAAAAAAAAAAAA=="}""")]
    [InlineData("""{"format":"astro-sync","v":1,"kdf":{"alg":"PBKDF2-SHA256","iter":600000,"salt":"AAEC"},"nonce":"8PHy8/T19vf4+fr7","data":"AAAAAAAAAAAAAAAAAAAAAA=="}""")]
    [InlineData("""{"format":"astro-sync","v":1}""")]
    [InlineData("roto")]
    public void Unknown_or_broken_envelopes_are_rejected(string json) =>
        Assert.Throws<FormatException>(() => SyncCrypto.Parse(json));
}

public class SyncMergeTests
{
    private static readonly DateTime T0 = new(2026, 11, 29, 12, 0, 0, DateTimeKind.Utc);
    private static readonly SyncKinds All = new(true, true, true);

    private static SyncLocal Local(
        IReadOnlyList<Bookmark>? bookmarks = null, IReadOnlyList<RemovedBookmark>? removed = null,
        IReadOnlyList<HistoryEntry>? history = null, DateTime? cleared = null,
        JsonObject? settings = null, DateTime? settingsUpdated = null) =>
        new(bookmarks ?? [], removed ?? [], history ?? [], cleared, settings ?? new JsonObject(), settingsUpdated);

    private static HistoryEntry H(string url, string title, DateTime last, int visits) =>
        new() { Url = url, Title = title, LastVisitUtc = last, Visits = visits };

    [Fact]
    public void Bookmark_removed_on_one_pc_is_removed_on_the_other()
    {
        // PC A lo quitó a las 11; PC B todavía lo tiene (agregado a las 10, o de un data.json viejo sin fecha).
        var remote = new SyncPayload
        {
            RemovedBookmarks = [new("https://a.com/", T0.AddHours(-1))],
            Bookmarks = [new("https://c.com/", "C", T0.AddHours(-3))],
        };
        var local = Local(bookmarks: [new("https://a.com/", "A", T0.AddHours(-2)), new("https://old.com/", "Viejo"), new("https://c.com/", "C", T0.AddHours(-3))]);

        var r = SyncMerge.Merge(local, remote, All, T0, "PC-B");

        Assert.Equal(["https://old.com/", "https://c.com/"], r.Bookmarks!.Select(b => b.Url));
        Assert.True(r.BookmarksChanged);
        Assert.Equal("https://a.com/", Assert.Single(r.RemovedBookmarks!).Url);
        Assert.Equal(r.Bookmarks, r.Upload.Bookmarks);
        Assert.True(r.UploadNeeded);
    }

    [Fact]
    public void Bookmark_readded_after_removal_wins_and_drops_tombstone()
    {
        var remote = new SyncPayload { RemovedBookmarks = [new("https://a.com", T0.AddHours(-2))] };
        var local = Local(bookmarks: [new("https://a.com/", "A otra vez", T0.AddHours(-1))]);

        var r = SyncMerge.Merge(local, remote, All, T0, "PC");

        Assert.Equal("A otra vez", Assert.Single(r.Bookmarks!).Title);
        Assert.Empty(r.RemovedBookmarks!);
        Assert.Empty(r.Upload.RemovedBookmarks);

        // Empate exacto: queda borrado.
        var tie = SyncMerge.Merge(Local(bookmarks: [new("https://a.com/", "A", T0)]),
            new SyncPayload { RemovedBookmarks = [new("https://a.com/", T0)] }, All, T0, "PC");
        Assert.Empty(tie.Bookmarks!);
    }

    [Fact]
    public void New_remote_bookmarks_go_after_local_ones_by_date_and_newest_title_wins()
    {
        var remote = new SyncPayload
        {
            Bookmarks =
            [
                new("https://z.com/", "Z", T0.AddHours(-1)),
                new("https://y.com/", "Y", T0.AddHours(-5)),
                new("https://a.com/", "A nuevo", T0.AddHours(-1)),
                new("javascript:alert(1)", "malo", T0),
            ],
        };
        var local = Local(bookmarks: [new("https://b.com/", "B", T0.AddHours(-9)), new("https://a.com/", "A", T0.AddHours(-8))]);

        var r = SyncMerge.Merge(local, remote, All, T0, "PC");

        Assert.Equal(["https://b.com/", "https://a.com/", "https://y.com/", "https://z.com/"], r.Bookmarks!.Select(b => b.Url));
        Assert.Equal("A nuevo", r.Bookmarks![1].Title);
    }

    [Fact]
    public void Tombstones_older_than_90_days_are_forgotten()
    {
        var old = T0.AddDays(-91);
        var recent = T0.AddDays(-89);
        var remote = new SyncPayload { RemovedBookmarks = [new("https://viejo.com/", old), new("https://reciente.com/", recent)] };
        var local = Local(bookmarks: [new("https://viejo.com/", "Viejo")], removed: [new("https://otro.com/", old)]);

        var r = SyncMerge.Merge(local, remote, All, T0, "PC");

        Assert.Equal("https://viejo.com/", Assert.Single(r.Bookmarks!).Url); // la lápida venció: el favorito vuelve
        Assert.Equal("https://reciente.com/", Assert.Single(r.RemovedBookmarks!).Url);
    }

    [Fact]
    public void History_keeps_maxima_newest_title_and_is_capped()
    {
        var local = Local(history: [H("https://a.com/", "A local", T0.AddHours(-1), 5), H("https://b.com/", "", T0.AddHours(-1), 1)]);
        var remote = new SyncPayload
        {
            History =
            [
                H("https://a.com", "A remoto", T0.AddHours(-2), 9),
                H("https://b.com/", "B remoto", T0, 2),
                H("https://c.com/", "", T0.AddHours(-3), 1),
            ],
        };

        var r = SyncMerge.Merge(local, remote, All, T0, "PC");

        Assert.Equal(["https://b.com/", "https://a.com/", "https://c.com/"], r.History!.Select(h => h.Url));
        var a = r.History![1];
        Assert.Equal(("A local", 9, T0.AddHours(-1)), (a.Title, a.Visits, a.LastVisitUtc));
        var b = r.History[0];
        Assert.Equal(("B remoto", 2, T0), (b.Title, b.Visits, b.LastVisitUtc));

        var many = Enumerable.Range(0, BrowserData.MaxHistory + 50).Select(i => H($"https://s{i}.com/", "", T0.AddSeconds(-i), 1)).ToList();
        var capped = SyncMerge.Merge(Local(history: many.Take(1000).ToList()), new SyncPayload { History = many.Skip(1000).ToList() }, All, T0, "PC");
        Assert.Equal(BrowserData.MaxHistory, capped.History!.Count);
        Assert.Equal("https://s0.com/", capped.History[0].Url);
        Assert.DoesNotContain(capped.History, h => h.Url == $"https://s{BrowserData.MaxHistory}.com/");
    }

    [Fact]
    public void Clearing_history_on_one_pc_clears_it_everywhere()
    {
        var clearedAt = T0.AddHours(-1);
        var remote = new SyncPayload
        {
            History = [H("https://antes.com/", "", T0.AddHours(-2), 1), H("https://despues.com/", "", T0.AddMinutes(-30), 1)],
            HistoryClearedUtc = clearedAt,
        };
        var local = Local(history: [H("https://local-antes.com/", "", T0.AddHours(-3), 4)]);

        var r = SyncMerge.Merge(local, remote, All, T0, "PC");

        Assert.Equal("https://despues.com/", Assert.Single(r.History!).Url);
        Assert.Equal(clearedAt, r.HistoryClearedUtc);
        Assert.True(r.HistoryChanged);
        Assert.Equal(clearedAt, r.Upload.HistoryClearedUtc);
    }

    [Fact]
    public void Settings_newest_date_wins_and_null_loses()
    {
        var local = new JsonObject { ["SearchUrl"] = "local", ["HttpsFirst"] = true };
        var remote = new JsonObject { ["SearchUrl"] = "remoto", ["DeOtraVersion"] = 7 };

        // La cuenta es más nueva: se aplican los de la cuenta y se suben tal cual.
        var r = SyncMerge.Merge(Local(settings: local, settingsUpdated: T0.AddHours(-2)),
            new SyncPayload { Settings = remote, SettingsUpdatedUtc = T0.AddHours(-1) }, All, T0, "PC");
        Assert.Equal("remoto", (string?)r.Settings!["SearchUrl"]);
        Assert.Equal(T0.AddHours(-1), r.SettingsUpdatedUtc);
        Assert.False(r.UploadNeeded);

        // Esta PC es más nueva: no se toca nada local; se suben los locales sobre los de la cuenta (lo desconocido queda).
        r = SyncMerge.Merge(Local(settings: local, settingsUpdated: T0),
            new SyncPayload { Settings = remote, SettingsUpdatedUtc = T0.AddHours(-1) }, All, T0, "PC");
        Assert.Null(r.Settings);
        Assert.Equal("local", (string?)r.Upload.Settings!["SearchUrl"]);
        Assert.Equal(7, (int?)r.Upload.Settings["DeOtraVersion"]);
        Assert.Equal(T0, r.Upload.SettingsUpdatedUtc);
        Assert.True(r.UploadNeeded);

        // PC nueva (sin fecha) contra la cuenta con fecha: gana la cuenta. Cuenta sin fecha contra PC con fecha: gana la PC.
        Assert.NotNull(SyncMerge.Merge(Local(settings: local), new SyncPayload { Settings = remote, SettingsUpdatedUtc = T0 }, All, T0, "PC").Settings);
        Assert.Null(SyncMerge.Merge(Local(settings: local, settingsUpdated: T0), new SyncPayload { Settings = remote }, All, T0, "PC").Settings);
        // Nadie tiene fecha: quedan los locales.
        Assert.Null(SyncMerge.Merge(Local(settings: local), new SyncPayload { Settings = remote }, All, T0, "PC").Settings);
    }

    [Fact]
    public void Kinds_turned_off_keep_whatever_the_account_has()
    {
        var remote = new SyncPayload
        {
            Bookmarks = [new("https://remoto.com/", "R", T0)],
            RemovedBookmarks = [new("https://quitado.com/", T0)],
            History = [H("https://visto.com/", "V", T0, 3)],
            HistoryClearedUtc = T0.AddDays(-1),
            Settings = new JsonObject { ["SearchUrl"] = "remoto" },
            SettingsUpdatedUtc = T0.AddDays(-2),
        };
        var local = Local(bookmarks: [new("https://local.com/", "L", T0)], history: [H("https://privado.com/", "P", T0, 1)],
            settings: new JsonObject { ["SearchUrl"] = "local" }, settingsUpdated: T0);

        var r = SyncMerge.Merge(local, remote, new SyncKinds(false, false, false), T0, "PC");

        Assert.Null(r.Bookmarks);
        Assert.Null(r.History);
        Assert.Null(r.Settings);
        Assert.False(r.LocalChanged);
        Assert.False(r.UploadNeeded);
        Assert.Equal("https://remoto.com/", Assert.Single(r.Upload.Bookmarks).Url);
        Assert.Equal("https://visto.com/", Assert.Single(r.Upload.History).Url);
        Assert.Equal("remoto", (string?)r.Upload.Settings!["SearchUrl"]);

        // Sólo el historial apagado: los favoritos sí se mezclan y el historial de la cuenta queda igual.
        r = SyncMerge.Merge(local, remote, new SyncKinds(true, false, true), T0, "PC");
        Assert.Equal(2, r.Bookmarks!.Count);
        Assert.Equal("https://visto.com/", Assert.Single(r.Upload.History).Url);
        Assert.Equal(T0.AddDays(-1), r.Upload.HistoryClearedUtc);
    }

    [Fact]
    public void Same_content_in_another_order_does_not_upload()
    {
        var remote = new SyncPayload
        {
            UpdatedUtc = T0.AddHours(-1),
            Device = "OTRA-PC",
            Bookmarks = [new("https://b.com/", "B", T0), new("https://a.com/", "A", T0)],
            Settings = new JsonObject { ["SearchUrl"] = "x" },
            SettingsUpdatedUtc = T0,
        };
        var local = Local(bookmarks: [new("https://a.com/", "A", T0), new("https://b.com/", "B", T0)],
            settings: new JsonObject { ["SearchUrl"] = "x" }, settingsUpdated: T0);

        var r = SyncMerge.Merge(local, remote, All, T0, "PC");

        Assert.False(r.UploadNeeded);
        Assert.False(r.LocalChanged);
        Assert.True(SyncMerge.Merge(local, null, All, T0, "PC").UploadNeeded); // la cuenta todavía no tiene datos
    }

    [Fact]
    public void Result_applies_to_local_data_and_settings()
    {
        var data = new BrowserData();
        data.AddBookmark("https://local.com/", "L", T0.AddHours(-3));
        data.AddVisit("https://local.com/", "L", T0.AddHours(-3));
        var settings = new Settings();
        var remote = new SyncPayload
        {
            Bookmarks = [new("https://remoto.com/", "R", T0.AddHours(-1))],
            History = [H("https://remoto.com/", "R", T0.AddHours(-1), 2)],
            Settings = new JsonObject { ["SearchUrl"] = "https://duckduckgo.com/?q=", ["RamBudgetMb"] = 4096 },
            SettingsUpdatedUtc = T0.AddHours(-1),
        };

        var r = SyncMerge.Merge(SyncLocal.From(data, settings), remote, SyncKinds.From(settings), T0, "PC");
        r.ApplyTo(data, settings);

        Assert.Equal(["https://local.com/", "https://remoto.com/"], data.Bookmarks.Select(b => b.Url));
        Assert.Equal(2, data.History.Count);
        Assert.Equal("https://duckduckgo.com/?q=", settings.SearchUrl);
        Assert.Equal(1024, settings.RamBudgetMb); // propio de cada PC: no viaja
        Assert.Equal(T0.AddHours(-1), settings.UpdatedUtc);
    }
}

public class SyncSettingsTests : IDisposable
{
    private readonly string _dir = Directory.CreateTempSubdirectory("navegador-sync").FullName;

    public void Dispose() => Directory.Delete(_dir, recursive: true);

    [Fact]
    public void Sync_json_leaves_out_machine_settings()
    {
        var json = new Settings().ToSyncJson();
        Assert.True(json.ContainsKey(nameof(Settings.SearchUrl)));
        Assert.True(json.ContainsKey(nameof(Settings.AllowSites)));
        foreach (var key in Settings.MachineOnly) Assert.False(json.ContainsKey(key), key);
    }

    [Fact]
    public void Apply_ignores_machine_keys_unknown_keys_and_bad_values()
    {
        var s = new Settings();
        s.ApplySyncJson(new JsonObject
        {
            ["SearchUrl"] = "https://duckduckgo.com/?q=",
            ["AllowSites"] = new JsonArray("a.com"),
            ["HttpsFirst"] = "no es bool",
            ["ApiPort"] = 9999,
            ["SyncHistory"] = false,
            ["Inventado"] = 1,
        }, new DateTime(2026, 11, 29, 0, 0, 0, DateTimeKind.Utc));
        Assert.Equal("https://duckduckgo.com/?q=", s.SearchUrl);
        Assert.Equal(["a.com"], s.AllowSites);
        Assert.True(s.HttpsFirst);
        Assert.Equal(47800, s.ApiPort);
        Assert.True(s.SyncHistory);
        Assert.Equal(new DateTime(2026, 11, 29, 0, 0, 0, DateTimeKind.Utc), s.UpdatedUtc);
    }

    [Fact]
    public void New_pc_has_no_date_and_save_stamps_only_synced_changes()
    {
        var path = Path.Combine(_dir, "settings.json");
        var s = Settings.LoadOrCreate(path);
        Assert.Null(s.UpdatedUtc);
        Assert.Null(Settings.LoadOrCreate(path).UpdatedUtc);

        var saved = 0;
        s.Saved += () => saved++;
        s.SyncHistory = false; // propio de esta PC: no cambia la fecha
        s.Save(path);
        Assert.Null(s.UpdatedUtc);
        Assert.Equal(1, saved);

        s.BlockNotifications = false;
        s.Save(path);
        Assert.NotNull(s.UpdatedUtc);
        var reloaded = Settings.LoadOrCreate(path);
        Assert.Equal(s.UpdatedUtc, reloaded.UpdatedUtc);
        Assert.False(reloaded.SyncHistory);

        s.SaveFromSync(path);
        Assert.Equal(2, saved);
    }

    [Fact]
    public void Old_settings_file_with_changes_dates_from_its_last_write()
    {
        var path = Path.Combine(_dir, "settings.json");
        File.WriteAllText(path, """{"SearchUrl": "https://duckduckgo.com/?q="}""");
        var written = new DateTime(2026, 10, 1, 8, 0, 0, DateTimeKind.Utc);
        File.SetLastWriteTimeUtc(path, written);
        Assert.Equal(written, Settings.LoadOrCreate(path).UpdatedUtc);

        File.WriteAllText(path, "{}"); // de fábrica: sin fecha, gana la cuenta
        Assert.Null(Settings.LoadOrCreate(path).UpdatedUtc);
    }

    [Fact]
    public void Reset_to_defaults_restores_everything_but_the_date()
    {
        var s = new Settings { SearchUrl = "x", SyncBookmarks = false, RamBudgetMb = 4096, UpdatedUtc = DateTime.UnixEpoch };
        s.AllowSites.Add("a.com");
        s.ResetToDefaults();
        Assert.Equal(new Settings().SearchUrl, s.SearchUrl);
        Assert.True(s.SyncBookmarks);
        Assert.Equal(1024, s.RamBudgetMb);
        Assert.Empty(s.AllowSites);
        Assert.Equal(DateTime.UnixEpoch, s.UpdatedUtc);
    }
}

public class GitHubSyncTests
{
    /// <summary>GitHub de mentira: responde según método y ruta, y anota cada pedido.</summary>
    private sealed class FakeGitHub(Func<HttpRequestMessage, string?, HttpResponseMessage> respond) : HttpMessageHandler
    {
        public List<(HttpMethod Method, string Url, string? Auth, string? Body)> Requests { get; } = [];

        protected override async Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken ct)
        {
            var body = request.Content is null ? null : await request.Content.ReadAsStringAsync(ct);
            Requests.Add((request.Method, request.RequestUri!.ToString(), request.Headers.Authorization?.ToString(), body));
            return respond(request, body);
        }
    }

    private static HttpResponseMessage Json(string json, HttpStatusCode status = HttpStatusCode.OK) =>
        new(status) { Content = new StringContent(json, Encoding.UTF8, "application/json") };

    [Fact]
    public async Task Finds_the_newest_astro_gist_and_follows_truncated_raw_url()
    {
        var fake = new FakeGitHub((req, _) => req.RequestUri!.AbsolutePath switch
        {
            "/gists" => Json("""
                [{"id":"viejo","updated_at":"2026-01-01T00:00:00Z","files":{"astro-sync.json":{}}},
                 {"id":"otro","updated_at":"2026-11-01T00:00:00Z","files":{"notas.txt":{}}},
                 {"id":"nuevo","updated_at":"2026-11-20T00:00:00Z","files":{"astro-sync.json":{}}}]
                """),
            "/gists/nuevo" => Json("""{"id":"nuevo","files":{"astro-sync.json":{"truncated":true,"content":"cort","raw_url":"https://gist.githubusercontent.com/u/nuevo/raw/astro-sync.json"}}}"""),
            "/u/nuevo/raw/astro-sync.json" => new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent("completo") },
            _ => new HttpResponseMessage(HttpStatusCode.NotFound),
        });
        var github = new GitHubSync(new HttpClient(fake));

        var remote = await github.FindAsync("tok", knownGistId: "borrado", CancellationToken.None);

        Assert.Equal(new GitHubRemote("nuevo", "completo"), remote);
        Assert.Equal(["https://api.github.com/gists/borrado", "https://api.github.com/gists?per_page=100&page=1",
            "https://api.github.com/gists/nuevo", "https://gist.githubusercontent.com/u/nuevo/raw/astro-sync.json"], fake.Requests.Select(r => r.Url));
        Assert.Equal("Bearer tok", fake.Requests[0].Auth);
        Assert.Null(fake.Requests[3].Auth); // el token nunca va a otro host
    }

    [Fact]
    public async Task Write_recreates_a_deleted_gist_as_secret()
    {
        var fake = new FakeGitHub((req, _) => req.Method == HttpMethod.Patch
            ? new HttpResponseMessage(HttpStatusCode.NotFound)
            : Json("""{"id":"creado"}""", HttpStatusCode.Created));
        var github = new GitHubSync(new HttpClient(fake));

        Assert.Equal("creado", await github.WriteAsync("tok", "borrado", "{\"format\":\"astro-sync\"}", CancellationToken.None));

        var post = fake.Requests[1];
        Assert.Equal(HttpMethod.Post, post.Method);
        var body = JsonNode.Parse(post.Body!)!;
        Assert.False((bool)body["public"]!);
        Assert.Equal(GitHubSync.GistDescription, (string?)body["description"]);
        Assert.Equal("{\"format\":\"astro-sync\"}", (string?)body["files"]![GitHubSync.FileName]!["content"]);
    }

    [Fact]
    public async Task Revoked_token_is_reported_as_unauthorized()
    {
        var github = new GitHubSync(new HttpClient(new FakeGitHub((_, _) => new HttpResponseMessage(HttpStatusCode.Unauthorized))));
        var ex = await Assert.ThrowsAsync<GitHubException>(() => github.GetLoginAsync("tok", CancellationToken.None));
        Assert.True(ex.Unauthorized);
    }
}
