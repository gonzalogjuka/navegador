using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace Navegador.Core.Sync;

/// <summary>Sobre cifrado de astro-sync.json: lo que ve GitHub. Salt, nonce y datos (texto cifrado + etiqueta de 16 bytes).</summary>
public sealed record SyncEnvelope(int Iterations, byte[] Salt, byte[] Nonce, byte[] Data);

/// <summary>La frase no abre los datos de la cuenta (o alguien los tocó).</summary>
public sealed class SyncKeyException() : Exception("La frase no coincide con la de tu cuenta.");

/// <summary>
/// Cifrado de la sincronización, hecho en la PC: GitHub sólo guarda el sobre y no puede leer nada. AES-256-GCM con clave
/// PBKDF2-HMAC-SHA256 de la frase del usuario (600.000 vueltas, salt de 16 bytes que crea la primera PC y no cambia),
/// nonce aleatorio de 12 bytes en cada escritura y AAD "astro-sync/1". El port a Rust (rust/) lo replica byte a byte;
/// el vector fijo está en tests/Navegador.Tests/SyncTests.cs.
/// </summary>
public static class SyncCrypto
{
    public const int Iterations = 600_000;
    public const int SaltSize = 16;
    public const int NonceSize = 12;
    public const int KeySize = 32;
    public const int TagSize = 16;
    public const string Format = "astro-sync";
    public const string KdfAlgorithm = "PBKDF2-SHA256";
    public static ReadOnlySpan<byte> Aad => "astro-sync/1"u8;

    public static byte[] NewSalt() => RandomNumberGenerator.GetBytes(SaltSize);

    /// <summary>Tarda ~medio segundo a propósito (frena a quien quiera adivinar la frase): llamalo fuera del hilo de la UI.</summary>
    public static byte[] DeriveKey(string passphrase, byte[] salt, int iterations = Iterations) =>
        Rfc2898DeriveBytes.Pbkdf2(Encoding.UTF8.GetBytes(passphrase), salt, iterations, HashAlgorithmName.SHA256, KeySize);

    /// <summary>
    /// Cifra. <paramref name="iterations"/> son las vueltas con que se derivó la clave (las del sobre que se leyó).
    /// <paramref name="nonce"/> sólo para el vector fijo de las pruebas: por defecto uno aleatorio nuevo (nunca repetir
    /// un nonce con la misma clave).
    /// </summary>
    public static SyncEnvelope Seal(byte[] key, byte[] salt, byte[] plaintext, int iterations = Iterations, byte[]? nonce = null)
    {
        nonce ??= RandomNumberGenerator.GetBytes(NonceSize);
        var data = new byte[plaintext.Length + TagSize];
        using var aes = new AesGcm(key, TagSize);
        aes.Encrypt(nonce, plaintext, data.AsSpan(0, plaintext.Length), data.AsSpan(plaintext.Length), Aad);
        return new SyncEnvelope(iterations, salt, nonce, data);
    }

    /// <summary>Descifra. <see cref="SyncKeyException"/> si la clave no es la de la cuenta.</summary>
    public static byte[] Open(byte[] key, SyncEnvelope envelope)
    {
        if (envelope.Data.Length < TagSize || envelope.Nonce.Length != NonceSize) throw new FormatException("Sobre de sincronización inválido.");
        var cipherLength = envelope.Data.Length - TagSize;
        var plaintext = new byte[cipherLength];
        using var aes = new AesGcm(key, TagSize);
        try
        {
            aes.Decrypt(envelope.Nonce, envelope.Data.AsSpan(0, cipherLength), envelope.Data.AsSpan(cipherLength), plaintext, Aad);
        }
        catch (CryptographicException)
        {
            throw new SyncKeyException();
        }
        return plaintext;
    }

    /// <summary>El archivo astro-sync.json, exacto: sin espacios, en este orden, Base64 estándar con relleno.</summary>
    public static string Serialize(SyncEnvelope e) =>
        $"{{\"format\":\"{Format}\",\"v\":1,\"kdf\":{{\"alg\":\"{KdfAlgorithm}\",\"iter\":{e.Iterations},\"salt\":\"{Convert.ToBase64String(e.Salt)}\"}},"
        + $"\"nonce\":\"{Convert.ToBase64String(e.Nonce)}\",\"data\":\"{Convert.ToBase64String(e.Data)}\"}}";

    /// <summary>Lee astro-sync.json. <see cref="FormatException"/> si no es un sobre que esta versión entienda.</summary>
    public static SyncEnvelope Parse(string json)
    {
        const string damaged = "Los datos de la cuenta están dañados.";
        const string newer = "Los datos de la cuenta son de una versión más nueva de Astro: actualizá Astro en esta PC.";
        try
        {
            using var doc = JsonDocument.Parse(json);
            var root = doc.RootElement;
            if (root.GetProperty("format").GetString() != Format) throw new FormatException(damaged);
            if (root.GetProperty("v").GetInt32() != 1) throw new FormatException(newer);
            var kdf = root.GetProperty("kdf");
            if (kdf.GetProperty("alg").GetString() != KdfAlgorithm) throw new FormatException(newer);
            var iterations = kdf.GetProperty("iter").GetInt32();
            if (iterations is < 100_000 or > 10_000_000) throw new FormatException(damaged);
            var salt = Convert.FromBase64String(kdf.GetProperty("salt").GetString() ?? "");
            var nonce = Convert.FromBase64String(root.GetProperty("nonce").GetString() ?? "");
            var data = Convert.FromBase64String(root.GetProperty("data").GetString() ?? "");
            if (salt.Length != SaltSize || nonce.Length != NonceSize || data.Length < TagSize) throw new FormatException(damaged);
            return new SyncEnvelope(iterations, salt, nonce, data);
        }
        catch (FormatException ex) when (ex.Message is not (damaged or newer)) // Base64 roto
        {
            throw new FormatException(damaged, ex);
        }
        catch (Exception ex) when (ex is JsonException or KeyNotFoundException or InvalidOperationException)
        {
            throw new FormatException(damaged, ex);
        }
    }
}
