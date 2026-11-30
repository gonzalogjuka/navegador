//! Medición de procesos (equivalente de lo que usa `MainWindow.Sample` en la versión C#): memoria privada y física,
//! tiempo de CPU y el porcentaje de la máquina entre dos muestras.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    GetActiveProcessorCount, GetCurrentProcessId, GetExitCodeProcess, GetProcessTimes, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION,
};

/// Código de salida de un proceso que sigue vivo (`STILL_ACTIVE`).
const STILL_ACTIVE: u32 = 259;
/// Todos los grupos de procesadores (`ALL_PROCESSOR_GROUPS`).
const ALL_PROCESSOR_GROUPS: u16 = 0xffff;

/// Memoria y CPU de un proceso en un momento.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessUsage {
    pub pid: u32,
    /// Memoria privada (lo mismo que `PrivateMemorySize64` de .NET).
    pub private_bytes: u64,
    /// Memoria física (working set).
    pub working_set_bytes: u64,
    /// Tiempo de CPU acumulado (kernel + usuario).
    pub cpu_time: Duration,
}

/// Handle de proceso que se cierra solo.
struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: el handle es nuestro y se cierra una sola vez.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn filetime_100ns(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

/// Lee la memoria y la CPU de un proceso. `None` si no existe, ya terminó o no hay permiso.
pub fn usage(pid: u32) -> Option<ProcessUsage> {
    if pid == 0 {
        return None;
    }
    // SAFETY: llamadas Win32 con punteros a variables locales válidas.
    unsafe {
        let handle = OwnedHandle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut code = 0u32;
        GetExitCodeProcess(handle.0, &mut code).ok()?;
        if code != STILL_ACTIVE {
            return None; // como .NET: un proceso que ya salió no se mide
        }
        let mut mem = PROCESS_MEMORY_COUNTERS_EX {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        GetProcessMemoryInfo(
            handle.0,
            &mut mem as *mut PROCESS_MEMORY_COUNTERS_EX as *mut PROCESS_MEMORY_COUNTERS,
            mem.cb,
        )
        .ok()?;
        let (mut creation, mut exit, mut kernel, mut user) =
            (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        GetProcessTimes(handle.0, &mut creation, &mut exit, &mut kernel, &mut user).ok()?;
        let total_100ns = filetime_100ns(kernel).saturating_add(filetime_100ns(user));
        Some(ProcessUsage {
            pid,
            private_bytes: mem.PrivateUsage as u64,
            working_set_bytes: mem.WorkingSetSize as u64,
            cpu_time: Duration::from_nanos(total_100ns.saturating_mul(100)),
        })
    }
}

/// Lee varios procesos; los que no se pueden medir se saltean.
pub fn usages(pids: &[u32]) -> Vec<ProcessUsage> {
    pids.iter().filter_map(|&pid| usage(pid)).collect()
}

/// Id del proceso actual.
pub fn current_pid() -> u32 {
    // SAFETY: sin argumentos ni efectos.
    unsafe { GetCurrentProcessId() }
}

/// Cantidad de procesadores lógicos de la máquina (como `Environment.ProcessorCount`), al menos 1.
pub fn processor_count() -> u32 {
    // SAFETY: sin punteros.
    let n = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
    if n > 0 {
        n
    } else {
        std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(1)
    }
}

/// Pares (pid, pid del padre) de todos los procesos, de una foto de Toolhelp32.
fn process_tree() -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    // SAFETY: la foto es nuestra y la entrada tiene `dwSize` puesto.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let snapshot = OwnedHandle(snapshot);
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        if Process32FirstW(snapshot.0, &mut entry).is_ok() {
            loop {
                out.push((entry.th32ProcessID, entry.th32ParentProcessID));
                if Process32NextW(snapshot.0, &mut entry).is_err() {
                    break;
                }
            }
        }
    }
    out
}

/// Hijos directos de un proceso.
pub fn child_processes(parent: u32) -> Vec<u32> {
    process_tree().into_iter().filter(|&(pid, ppid)| ppid == parent && pid != parent).map(|(pid, _)| pid).collect()
}

/// Todos los descendientes de un proceso (hijos, nietos, …), sin incluirlo a él.
pub fn descendants(root: u32) -> Vec<u32> {
    let tree = process_tree();
    let mut seen = HashSet::from([root]);
    let mut out = Vec::new();
    let mut frontier = vec![root];
    while let Some(parent) = frontier.pop() {
        for &(pid, ppid) in &tree {
            // `seen` evita ciclos por pids reusados.
            if ppid == parent && seen.insert(pid) {
                out.push(pid);
                frontier.push(pid);
            }
        }
    }
    out
}

/// Resultado de una muestra de [`CpuMeter`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CpuSample {
    /// Porcentaje de la máquina de todos los procesos medidos; `None` en la primera muestra.
    pub total_pct: Option<f64>,
    /// Porcentaje de la máquina del subconjunto (por ejemplo los renderers); `None` en la primera muestra.
    pub subset_pct: Option<f64>,
}

/// Calcula el porcentaje de CPU de la máquina (todos los núcleos = 100 %) entre una muestra y la anterior, como
/// `MainWindow.Sample` en C#: guarda el tiempo de CPU de cada pid y el momento de la muestra.
#[derive(Debug)]
pub struct CpuMeter {
    last: HashMap<u32, Duration>,
    last_at: Option<Instant>,
    processors: u32,
}

impl Default for CpuMeter {
    fn default() -> Self {
        Self::new()
    }
}

impl CpuMeter {
    pub fn new() -> Self {
        Self { last: HashMap::new(), last_at: None, processors: processor_count() }
    }

    /// Registra una muestra ya leída y devuelve los porcentajes desde la anterior. Los pids nuevos no suman en esta
    /// vuelta (no hay tiempo previo con qué comparar); los que desaparecieron se olvidan.
    pub fn sample(&mut self, usages: &[ProcessUsage], subset: &HashSet<u32>) -> CpuSample {
        let now = Instant::now();
        let (mut delta, mut subset_delta) = (Duration::ZERO, Duration::ZERO);
        let mut cpu = HashMap::with_capacity(usages.len());
        for u in usages {
            cpu.insert(u.pid, u.cpu_time);
            if let Some(&before) = self.last.get(&u.pid) {
                let d = u.cpu_time.saturating_sub(before);
                delta += d;
                if subset.contains(&u.pid) {
                    subset_delta += d;
                }
            }
        }
        let mut result = CpuSample { total_pct: None, subset_pct: None };
        if let Some(at) = self.last_at {
            let elapsed_ms = now.duration_since(at).as_secs_f64() * 1000.0;
            if elapsed_ms > 0.0 {
                let capacity = elapsed_ms * self.processors as f64;
                let pct = |d: Duration| ((d.as_secs_f64() * 1000.0 / capacity * 100.0) * 100.0).round() / 100.0;
                result = CpuSample { total_pct: Some(pct(delta)), subset_pct: Some(pct(subset_delta)) };
            }
        }
        self.last = cpu;
        self.last_at = Some(now);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    #[test]
    fn current_process_has_memory() {
        let u = usage(current_pid()).expect("el proceso actual se mide");
        assert!(u.private_bytes > 0);
        assert!(u.working_set_bytes > 0);
        assert_eq!(usages(&[current_pid(), 0]).len(), 1);
    }

    #[test]
    fn bogus_pid_is_none() {
        assert!(usage(0).is_none());
        assert!(usage(0xFFFF_FFF0).is_none());
    }

    #[test]
    fn cpu_meter_measures_burn() {
        let me = current_pid();
        let subset = HashSet::from([me]);
        let mut meter = CpuMeter::new();
        let first = meter.sample(&usages(&[me]), &subset);
        assert_eq!(first.total_pct, None);
        let start = Instant::now();
        let mut x = 0u64;
        while start.elapsed() < Duration::from_millis(200) {
            x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(7));
        }
        let second = meter.sample(&usages(&[me]), &subset);
        let total = second.total_pct.expect("segunda muestra con porcentaje");
        assert!(total >= 0.0 && total <= 100.0 + 1e-9, "{total}");
        assert_eq!(second.subset_pct, Some(total));
    }

    #[test]
    fn descendants_include_spawned_child() {
        let mut child = std::process::Command::new("cmd")
            .args(["/c", "ping -n 3 127.0.0.1 >nul"])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("se lanza cmd");
        let pid = child.id();
        let direct = child_processes(current_pid());
        let all = descendants(current_pid());
        let _ = child.wait();
        assert!(direct.contains(&pid), "{direct:?}");
        assert!(all.contains(&pid), "{all:?}");
    }
}
