//! Una sola instancia por carpeta de datos. Dos procesos escribirían la misma sesión y los mismos favoritos (gana el
//! último) y uno podría borrar el perfil privado del otro. El segundo arranque le pasa su pedido (dirección,
//! --private) al primero por un pipe con nombre que sólo puede abrir el mismo usuario, y termina sin crear ventanas ni
//! log. Cada --data-dir es otra instancia (las pruebas con carpetas temporales no chocan con el navegador abierto).
//!
//! Mismo mutex, mismo pipe y misma línea JSON que `SingleInstance.cs`: una instancia C# y una Rust sobre la misma
//! carpeta se reconocen y se pasan pedidos.

use std::ffi::c_void;
use std::fmt;
use std::io;
use std::path::Path;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_BUSY,
    ERROR_PIPE_CONNECTED, GENERIC_WRITE, GetLastError, HANDLE, HLOCAL, LocalFree, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_KERNEL_OBJECT,
};
use windows::Win32::Security::{
    GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_OWNER,
    TOKEN_QUERY, TokenOwner,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_INBOUND, READ_CONTROL, ReadFile,
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, GetCurrentProcess, INFINITE, OpenProcessToken, ReleaseMutex, SetEvent,
    WaitForMultipleObjects,
};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
use windows::core::{HSTRING, PWSTR};

/// Lo que el segundo arranque le pide al primero. Viaja como una línea JSON con los nombres de la versión C#
/// (`{"Url":...,"Private":...}`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    #[serde(rename = "Url", default)]
    pub url: Option<String>,
    #[serde(rename = "Private", default)]
    pub private: bool,
}

#[derive(Debug)]
pub enum Error {
    /// La otra instancia existe pero no atendió el pipe en 5 segundos.
    Timeout,
    /// El pipe existe pero no es del usuario actual (otro proceso tomó el nombre).
    ForeignOwner,
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Timeout => f.write_str("la otra instancia no atendió el pedido a tiempo"),
            Error::ForeignOwner => f.write_str("el pipe de la otra instancia no es del usuario actual"),
            Error::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Error { Error::Io(e) }
}

impl From<windows::core::Error> for Error {
    fn from(e: windows::core::Error) -> Error { Error::Io(e.into()) }
}

/// Cuánto espera el segundo arranque a que el primero atienda (como `Connect(5000)` en C#).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Un pedido es una dirección: una línea más larga que esto no es de Astro y se descarta.
const MAX_LINE: usize = 64 * 1024;

/// La instancia dueña de la carpeta de datos. Al soltarla se deja de atender el pipe y se libera el mutex.
pub struct SingleInstance {
    mutex: Handle,
    /// Evento manual que corta el hilo que atiende el pipe.
    stop: Handle,
    /// El pipe se crea al tomar la instancia (los pedidos que lleguen antes de `listen` quedan en espera) y pasa al
    /// hilo de `listen`.
    pipe: Option<Handle>,
    listener: Option<JoinHandle<()>>,
}

impl SingleInstance {
    /// Devuelve la instancia si este proceso es el primero para `root`; `None` si ya había otro (y ya le pasó el
    /// pedido). `Err(Error::Timeout)` si la otra instancia existe pero no atiende el pipe.
    pub fn try_acquire(root: &Path, request: &Request) -> Result<Option<SingleInstance>, Error> {
        let key = key_for(root)?;
        let mutex = Handle(unsafe { CreateMutexW(None, true, &HSTRING::from(format!(r"Local\Navegador-{key}"))) }?);
        let pipe_name = HSTRING::from(format!(r"\\.\pipe\Navegador-{key}"));
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            drop(mutex);
            forward(&pipe_name, request)?;
            return Ok(None);
        }
        let pipe = create_pipe(&pipe_name)?;
        let stop = Handle(unsafe { CreateEventW(None, true, false, None) }?);
        Ok(Some(SingleInstance { mutex, stop, pipe: Some(pipe), listener: None }))
    }

    /// Atiende pedidos de otros arranques en un hilo de fondo, de a uno, hasta soltar la instancia; `on_request`
    /// corre en ese hilo. Sólo la primera llamada tiene efecto.
    pub fn listen(&mut self, on_request: impl Fn(Request) + Send + 'static) {
        let Some(pipe) = self.pipe.take() else { return };
        let stop = Borrowed(self.stop.0);
        self.listener = Some(thread::spawn(move || serve(pipe, stop, on_request)));
    }
}

impl Drop for SingleInstance {
    /// Conviene soltarla en el hilo que la creó: el mutex es de ese hilo y desde otro sólo se cierra (igual queda
    /// libre al cerrarse el último handle).
    fn drop(&mut self) {
        unsafe { _ = SetEvent(self.stop.0) };
        if let Some(listener) = self.listener.take() {
            _ = listener.join();
        }
        self.pipe = None;
        unsafe { _ = ReleaseMutex(self.mutex.0) };
    }
}

/// Primeros 16 caracteres hexadecimales (mayúsculas) del SHA-256 de la ruta completa en minúsculas, sin barras finales.
fn key_for(root: &Path) -> io::Result<String> {
    let full = std::path::absolute(root)?;
    let full = full.to_string_lossy();
    // Como ToLowerInvariant: correspondencia simple, un carácter por carácter.
    let lower: String =
        full.trim_end_matches('\\').chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
    let hash = Sha256::digest(lower.as_bytes());
    Ok(hash.iter().take(8).map(|b| format!("{b:02X}")).collect())
}

/// Le pasa el pedido a la instancia que ya está abierta.
fn forward(pipe_name: &HSTRING, request: &Request) -> Result<(), Error> {
    // Este proceso lo abrió el usuario, así que puede ceder el permiso de pasar una ventana al frente.
    unsafe { _ = AllowSetForegroundWindow(ASFW_ANY) };
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let pipe = loop {
        let opened = unsafe {
            CreateFileW(
                pipe_name,
                GENERIC_WRITE.0 | READ_CONTROL.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                None,
            )
        };
        let e = match opened {
            Ok(h) => break Handle(h),
            Err(e) => e,
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(Error::Timeout);
        }
        if e.code() == ERROR_PIPE_BUSY.to_hresult() {
            // Otro arranque está pasando su pedido: se espera a que el pipe se libere.
            unsafe { _ = WaitNamedPipeW(pipe_name, remaining.as_millis().max(1) as u32) };
        } else if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() {
            // La otra instancia todavía no creó el pipe (o lo está recreando).
            thread::sleep(remaining.min(Duration::from_millis(20)));
        } else {
            return Err(e.into());
        }
    };

    // Como PipeOptions.CurrentUserOnly: el pipe tiene que ser del mismo dueño que este proceso.
    if owner_of(&pipe)? != current_owner()? {
        return Err(Error::ForeignOwner);
    }

    let mut line = serde_json::to_vec(request).map_err(io::Error::other)?;
    line.push(b'\n');
    let mut rest = line.as_slice();
    while !rest.is_empty() {
        let mut written = 0u32;
        unsafe { WriteFile(pipe.0, Some(rest), Some(&mut written), None) }?;
        rest = &rest[written as usize..];
    }
    Ok(())
}

/// Crea el pipe de entrada con una sola instancia, sólo para el dueño del proceso (el mismo descriptor que arma
/// .NET con PipeOptions.CurrentUserOnly) y sin clientes remotos.
fn create_pipe(name: &HSTRING) -> io::Result<Handle> {
    let owner = current_owner()?;
    let sddl = HSTRING::from(format!("O:{owner}D:P(A;;FRFW;;;{owner})"));
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&sddl, SDDL_REVISION_1, &mut sd, None) }?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: false.into(),
    };
    let pipe = unsafe {
        CreateNamedPipeW(
            name,
            PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            4096,
            0,
            Some(&attributes),
        )
    };
    let error = io::Error::last_os_error();
    unsafe { LocalFree(Some(HLOCAL(sd.0))) };
    if pipe.is_invalid() { Err(error) } else { Ok(Handle(pipe)) }
}

/// Bucle del hilo de `listen`: conectar, leer una línea, desconectar, hasta que se marque `stop`.
fn serve(pipe: Handle, stop: Borrowed, on_request: impl Fn(Request)) {
    let Ok(event) = (unsafe { CreateEventW(None, true, false, None) }) else { return };
    let event = Handle(event);
    loop {
        let mut ov = OVERLAPPED { hEvent: event.0, ..Default::default() };
        match unsafe { ConnectNamedPipe(pipe.0, Some(&mut ov)) } {
            Ok(()) => {}
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => match wait_io(&pipe, &mut ov, stop.0) {
                Io::Done(_) => {}
                Io::Failed => {
                    unsafe { _ = DisconnectNamedPipe(pipe.0) };
                    continue;
                }
                Io::Stopped => return,
            },
            // El cliente ya se conectó (o ya escribió y cerró) antes de esperarlo: lo escrito sigue en el pipe.
            Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() || e.code() == ERROR_NO_DATA.to_hresult() => {}
            Err(_) => {
                unsafe { _ = DisconnectNamedPipe(pipe.0) };
                // Un error raro no debe convertirse en un bucle que consume CPU.
                if wait_stop(stop.0, 100) {
                    return;
                }
                continue;
            }
        }

        let line = match read_line(&pipe, event.0, stop.0) {
            Some(line) => line,
            None if wait_stop(stop.0, 0) => return,
            None => Vec::new(),
        };
        unsafe { _ = DisconnectNamedPipe(pipe.0) };
        if let Some(request) = parse(&line) {
            on_request(request);
        }
    }
}

/// Lee hasta el primer salto de línea o hasta que el cliente cierre. `None` si se marcó `stop` o la línea es
/// demasiado larga.
fn read_line(pipe: &Handle, event: HANDLE, stop: HANDLE) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    let mut buf = [0u8; 4096];
    while !line.contains(&b'\n') {
        if line.len() > MAX_LINE {
            return None;
        }
        let mut ov = OVERLAPPED { hEvent: event, ..Default::default() };
        let read = match unsafe { ReadFile(pipe.0, Some(&mut buf), None, Some(&mut ov)) } {
            Err(e) if e.code() != ERROR_IO_PENDING.to_hresult() => break, // el cliente cerró
            _ => wait_io(pipe, &mut ov, stop),
        };
        match read {
            Io::Done(0) | Io::Failed => break,
            Io::Done(n) => line.extend_from_slice(&buf[..n as usize]),
            Io::Stopped => return None,
        }
    }
    Some(line)
}

/// Como el ReadLine + JsonSerializer.Deserialize de la versión C#: una línea que no se entiende se ignora.
fn parse(bytes: &[u8]) -> Option<Request> {
    let line = bytes.split(|&b| b == b'\n').next()?;
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let line = line.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(line);
    if line.is_empty() {
        return None;
    }
    serde_json::from_str(&String::from_utf8_lossy(line)).ok()
}

enum Io {
    Done(u32),
    Failed,
    Stopped,
}

/// Espera una operación con OVERLAPPED ya iniciada, o el evento `stop` (y entonces la cancela).
fn wait_io(pipe: &Handle, ov: &mut OVERLAPPED, stop: HANDLE) -> Io {
    let signaled = unsafe { WaitForMultipleObjects(&[ov.hEvent, stop], false, INFINITE) };
    let mut transferred = 0u32;
    if signaled != WAIT_OBJECT_0 {
        // `stop` (o una espera fallida): se cancela y se espera que el sistema suelte el OVERLAPPED.
        unsafe {
            _ = CancelIoEx(pipe.0, Some(ov));
            _ = GetOverlappedResult(pipe.0, ov, &mut transferred, true);
        }
        return Io::Stopped;
    }
    match unsafe { GetOverlappedResult(pipe.0, ov, &mut transferred, false) } {
        Ok(()) => Io::Done(transferred),
        Err(_) => Io::Failed,
    }
}

/// Si `stop` está marcado (esperando hasta `ms` milisegundos).
fn wait_stop(stop: HANDLE, ms: u32) -> bool {
    unsafe { WaitForMultipleObjects(&[stop], false, ms) == WAIT_OBJECT_0 }
}

/// SID (en texto) del dueño que el token pone a los objetos nuevos: el mismo que usa .NET para CurrentUserOnly.
fn current_owner() -> io::Result<String> {
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }?;
    let token = Handle(token);
    let mut len = 0u32;
    _ = unsafe { GetTokenInformation(token.0, TokenOwner, None, 0, &mut len) };
    // u64 para que TOKEN_OWNER quede alineado.
    let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
    unsafe { GetTokenInformation(token.0, TokenOwner, Some(buf.as_mut_ptr().cast()), len, &mut len) }?;
    let owner = unsafe { &*buf.as_ptr().cast::<TOKEN_OWNER>() };
    sid_string(owner.Owner)
}

/// SID (en texto) del dueño del pipe abierto.
fn owner_of(pipe: &Handle) -> io::Result<String> {
    let mut owner = PSID::default();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        GetSecurityInfo(
            pipe.0,
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            Some(&mut sd),
        )
    }
    .ok()?;
    let sid = sid_string(owner);
    unsafe { LocalFree(Some(HLOCAL(sd.0))) };
    sid
}

fn sid_string(sid: PSID) -> io::Result<String> {
    let mut text = PWSTR::null();
    unsafe { ConvertSidToStringSidW(sid, &mut text) }?;
    let result = unsafe { text.to_string() }.map_err(io::Error::other);
    unsafe { LocalFree(Some(HLOCAL(text.0.cast::<c_void>()))) };
    result
}

/// Handle propio; se cierra al soltarlo.
struct Handle(HANDLE);

// Un handle de kernel se puede usar desde cualquier hilo.
unsafe impl Send for Handle {}

impl Drop for Handle {
    fn drop(&mut self) { unsafe { _ = CloseHandle(self.0) } }
}

/// Handle prestado al hilo de `listen`; el dueño lo cierra recién después de esperar que el hilo termine.
#[derive(Clone, Copy)]
struct Borrowed(HANDLE);

unsafe impl Send for Borrowed {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{BuildHasher, RandomState};
    use std::path::PathBuf;
    use std::sync::mpsc;

    fn random_root() -> PathBuf {
        std::env::temp_dir().join(format!("astro-single-instance-{:016x}", RandomState::new().hash_one(0u8)))
    }

    #[test]
    fn second_start_forwards_its_request_to_the_first() {
        let root = random_root();
        let mut first = SingleInstance::try_acquire(&root, &Request::default()).unwrap().expect("primera instancia");

        // Un pedido que llega antes de `listen` queda esperando en el pipe.
        let early = Request { url: Some("https://example.com/ñ?a=1&b=<2>".into()), private: false };
        let forwarded = SingleInstance::try_acquire(&root, &early);
        assert!(forwarded.unwrap().is_none());

        let (tx, rx) = mpsc::channel();
        first.listen(move |r| _ = tx.send(r));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), early);

        let late = Request { url: None, private: true };
        let forwarded = SingleInstance::try_acquire(&root, &late);
        assert!(forwarded.unwrap().is_none());
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), late);

        drop(first);
        // Suelta la instancia, otro arranque vuelve a ser el primero.
        assert!(SingleInstance::try_acquire(&root, &Request::default()).unwrap().is_some());
    }

    #[test]
    fn request_json_matches_the_csharp_record() {
        let r = Request { url: Some("https://a.b/".into()), private: true };
        assert_eq!(serde_json::to_string(&r).unwrap(), r#"{"Url":"https://a.b/","Private":true}"#);
        assert_eq!(
            serde_json::to_string(&Request::default()).unwrap(),
            r#"{"Url":null,"Private":false}"#
        );
        // System.Text.Json escapa lo que no es ASCII y los caracteres de HTML.
        assert_eq!(
            parse(br#"{"Url":"https://x.y/\u00F1?a=1\u0026b=\u003C2\u003E","Private":false}"#),
            Some(Request { url: Some("https://x.y/ñ?a=1&b=<2>".into()), private: false })
        );
        assert_eq!(parse(b"\xEF\xBB\xBF{\"Private\":true}\r\nbasura"), Some(Request { url: None, private: true }));
        assert_eq!(parse(b"null"), None);
        assert_eq!(parse(b""), None);
    }

    #[test]
    fn key_matches_csharp_and_ignores_case_and_trailing_slashes() {
        let a = key_for(Path::new(r"C:\Datos\Astro")).unwrap();
        // El valor que calcula KeyFor en C# para la misma carpeta.
        assert_eq!(a, "91C6FD99BA1C62CB");
        assert_eq!(a, key_for(Path::new(r"c:\datos\ASTRO\\")).unwrap());
        assert_ne!(a, key_for(Path::new(r"C:\Datos\Otro")).unwrap());
    }
}
