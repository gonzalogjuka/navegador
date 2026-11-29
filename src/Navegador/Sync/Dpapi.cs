using System.Runtime.InteropServices;
using System.Security.Cryptography;

namespace Navegador.Sync;

/// <summary>
/// DPAPI de Windows con el usuario actual: lo que se protege acá sólo lo puede abrir este usuario en esta PC (ni copiando
/// sync.json a otra PC u otro usuario). Guarda el token de GitHub y la clave derivada de la frase.
/// </summary>
internal static unsafe partial class Dpapi
{
    private const int UiForbidden = 0x1;
    private static ReadOnlySpan<byte> Entropy => "astro-sync"u8;

    [StructLayout(LayoutKind.Sequential)]
    private struct Blob
    {
        public int Size;
        public byte* Data;
    }

    [LibraryImport("crypt32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool CryptProtectData(Blob* dataIn, char* description, Blob* entropy, void* reserved, void* prompt, int flags, Blob* dataOut);

    [LibraryImport("crypt32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool CryptUnprotectData(Blob* dataIn, char** description, Blob* entropy, void* reserved, void* prompt, int flags, Blob* dataOut);

    [LibraryImport("kernel32.dll")]
    private static partial nint LocalFree(nint memory);

    public static byte[] Protect(byte[] data) => Run(data, protect: true);

    /// <summary>Null si no se puede abrir (otra PC u otro usuario, o el archivo se dañó).</summary>
    public static byte[]? Unprotect(byte[] data)
    {
        try { return Run(data, protect: false); }
        catch (CryptographicException) { return null; }
    }

    private static byte[] Run(byte[] data, bool protect)
    {
        fixed (byte* input = data)
        fixed (byte* entropy = Entropy)
        {
            var inBlob = new Blob { Size = data.Length, Data = input };
            var entropyBlob = new Blob { Size = Entropy.Length, Data = entropy };
            Blob outBlob = default;
            var ok = protect
                ? CryptProtectData(&inBlob, null, &entropyBlob, null, null, UiForbidden, &outBlob)
                : CryptUnprotectData(&inBlob, null, &entropyBlob, null, null, UiForbidden, &outBlob);
            if (!ok) throw new CryptographicException(Marshal.GetLastPInvokeError());
            try { return new ReadOnlySpan<byte>(outBlob.Data, outBlob.Size).ToArray(); }
            finally { LocalFree((nint)outBlob.Data); }
        }
    }
}
