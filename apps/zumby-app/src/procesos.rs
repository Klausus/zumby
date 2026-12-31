//! Lo que gasta cada proceso de Zumby (Ajustes › Rendimiento y Módulos y cuentas): memoria,
//! tiempo de CPU, procesos hijos y su nombre.
//!
//! La memoria, en macOS, es la **huella física**, lo mismo que muestra el Monitor de Actividad
//! (§13: el RSS cuenta también las librerías compartidas del sistema y sale el doble). En Linux,
//! el RSS. En Windows, de momento nada (TODO: `GetProcessMemoryInfo` y `GetProcessTimes`).

/// Memoria y tiempo de CPU acumulado de un proceso.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Medida {
    pub memoria: Option<u64>,
    /// Nanosegundos de CPU (usuario + sistema) desde que arrancó.
    pub cpu_ns: Option<u64>,
}

#[cfg(target_os = "macos")]
// `mach_timebase_info` de libc está marcada como obsoleta (piden el crate mach2), pero funciona.
#[allow(deprecated)]
pub fn medir(pid: u32) -> Medida {
    let Ok(pid) = libc::c_int::try_from(pid) else { return Medida::default() };
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
    // SAFETY: `info` mide lo que pide RUSAGE_INFO_V2 y la función solo escribe en él.
    let r = unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, info.as_mut_ptr().cast()) };
    if r != 0 {
        return Medida::default();
    }
    // SAFETY: con r == 0 la función ha rellenado la estructura.
    let info = unsafe { info.assume_init() };
    // Los tiempos van en unidades de `mach_absolute_time` (en Apple Silicon no son nanosegundos).
    let mut base = libc::mach_timebase_info { numer: 1, denom: 1 };
    // SAFETY: solo escribe en `base`.
    unsafe { libc::mach_timebase_info(&mut base) };
    let ticks = u128::from(info.ri_user_time + info.ri_system_time);
    let ns = ticks * u128::from(base.numer) / u128::from(base.denom.max(1));
    Medida { memoria: Some(info.ri_phys_footprint), cpu_ns: u64::try_from(ns).ok() }
}

#[cfg(target_os = "linux")]
pub fn medir(pid: u32) -> Medida {
    let memoria = std::fs::read_to_string(format!("/proc/{pid}/status")).ok().and_then(|estado| {
        let linea = estado.lines().find(|l| l.starts_with("VmRSS:"))?;
        let kb: u64 = linea.split_whitespace().nth(1)?.parse().ok()?;
        Some(kb * 1024)
    });
    let cpu_ns = campos_stat(pid).and_then(|c| {
        let (usuario, sistema): (u64, u64) = (c.get(11)?.parse().ok()?, c.get(12)?.parse().ok()?);
        // SAFETY: sysconf no tiene efectos.
        let hz = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok().filter(|h| *h > 0)?;
        Some((usuario + sistema) * 1_000_000_000 / hz)
    });
    Medida { memoria, cpu_ns }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn medir(_pid: u32) -> Medida {
    Medida::default()
}

/// Los campos de `/proc/<pid>/stat` que van después del nombre (el primero es el estado).
#[cfg(target_os = "linux")]
fn campos_stat(pid: u32) -> Option<Vec<String>> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, resto) = stat.rsplit_once(')')?;
    Some(resto.split_whitespace().map(str::to_string).collect())
}

/// Procesos hijos directos.
#[cfg(target_os = "macos")]
pub fn hijos(pid: u32) -> Vec<u32> {
    let Ok(pid) = libc::c_int::try_from(pid) else { return Vec::new() };
    let mut pids = vec![0 as libc::pid_t; 256];
    let bytes = libc::c_int::try_from(pids.len() * std::mem::size_of::<libc::pid_t>()).unwrap_or(0);
    // SAFETY: el búfer tiene el tamaño que se dice.
    let n = unsafe { libc::proc_listchildpids(pid, pids.as_mut_ptr().cast(), bytes) };
    let n = usize::try_from(n).unwrap_or(0).min(pids.len());
    pids[..n].iter().filter_map(|p| u32::try_from(*p).ok()).filter(|p| *p > 0).collect()
}

#[cfg(target_os = "linux")]
pub fn hijos(pid: u32) -> Vec<u32> {
    let Ok(dir) = std::fs::read_dir("/proc") else { return Vec::new() };
    dir.filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter(|hijo| campos_stat(*hijo).and_then(|c| c.get(1)?.parse::<u32>().ok()) == Some(pid))
        .collect()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn hijos(_pid: u32) -> Vec<u32> {
    Vec::new()
}

/// Nombre del ejecutable del proceso.
#[cfg(target_os = "macos")]
pub fn nombre(pid: u32) -> Option<String> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let mut buf = [0u8; 256];
    // SAFETY: el búfer tiene el tamaño que se dice.
    let n = unsafe { libc::proc_name(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    let n = usize::try_from(n).ok().filter(|n| *n > 0)?;
    Some(String::from_utf8_lossy(&buf[..n.min(buf.len())]).into_owned())
}

#[cfg(target_os = "linux")]
pub fn nombre(pid: u32) -> Option<String> {
    Some(std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?.trim().to_string())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn nombre(_pid: u32) -> Option<String> {
    None
}

/// Solo la memoria.
pub fn medir_memoria(pid: u32) -> Option<u64> {
    medir(pid).memoria
}

/// "52 MB".
pub fn texto_memoria(bytes: u64) -> String {
    format!("{} MB", (bytes + 512 * 1024) / (1024 * 1024))
}

/// CPU entre dos medidas, en % de un núcleo (como el Monitor de Actividad: 100 % es un núcleo
/// entero).
pub fn porcentaje_cpu(antes_ns: u64, ahora_ns: u64, pasado: std::time::Duration) -> f32 {
    let pasado = pasado.as_nanos();
    if pasado == 0 {
        return 0.0;
    }
    (u128::from(ahora_ns.saturating_sub(antes_ns)) * 1000 / pasado) as f32 / 10.0
}

/// "0,4 %", "12 %".
pub fn texto_cpu(porcentaje: f32) -> String {
    let n = if porcentaje < 10.0 {
        format!("{porcentaje:.1}").replace('.', zumby_i18n::coma())
    } else {
        format!("{porcentaje:.0}")
    };
    zumby_i18n::t!("{n} %")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn la_propia_app_gasta_algo() {
        if cfg!(any(target_os = "macos", target_os = "linux")) {
            let m = medir(std::process::id());
            assert!(m.memoria.expect("memoria del propio proceso") > 1024 * 1024);
            // Gasta un poco de CPU y comprueba que el contador avanza.
            let antes = m.cpu_ns.expect("CPU del propio proceso");
            let mut x = 0u64;
            for i in 0..20_000_000u64 {
                x = x.wrapping_add(i * i);
            }
            std::hint::black_box(x);
            let despues = medir(std::process::id()).cpu_ns.unwrap();
            assert!(despues > antes, "{antes} → {despues}");
        }
        assert_eq!(texto_memoria(52 * 1024 * 1024 + 100), "52 MB");
    }

    #[test]
    fn hijos_y_nombres() {
        if !cfg!(any(target_os = "macos", target_os = "linux")) {
            return;
        }
        let mut hijo = std::process::Command::new("sleep").arg("5").spawn().unwrap();
        let pids = hijos(std::process::id());
        let su_nombre = nombre(hijo.id());
        let _ = hijo.kill();
        let _ = hijo.wait();
        assert!(pids.contains(&hijo.id()), "{pids:?} no tiene {}", hijo.id());
        assert_eq!(su_nombre.as_deref(), Some("sleep"));
    }

    #[test]
    fn porcentajes() {
        let s = Duration::from_secs(2);
        assert_eq!(porcentaje_cpu(0, 1_000_000_000, s), 50.0);
        assert_eq!(porcentaje_cpu(0, 10_000_000, s), 0.5);
        assert_eq!(texto_cpu(0.5), "0,5 %");
        assert_eq!(texto_cpu(41.3), "41 %");
        assert_eq!(porcentaje_cpu(5, 3, s), 0.0);
    }
}
