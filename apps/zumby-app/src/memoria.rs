//! Memoria que gasta un proceso (los módulos, en Ajustes › Módulos y cuentas).
//!
//! En macOS es la **huella física**, lo mismo que muestra el Monitor de Actividad (§13: el RSS
//! cuenta también las librerías compartidas del sistema y sale el doble). En Linux, el RSS.

/// Bytes de memoria del proceso, si se pueden saber.
#[cfg(target_os = "macos")]
pub fn de_proceso(pid: u32) -> Option<u64> {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
    let pid = libc::c_int::try_from(pid).ok()?;
    // SAFETY: `info` mide lo que pide RUSAGE_INFO_V2 y la función solo escribe en él.
    let r = unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, info.as_mut_ptr().cast()) };
    // SAFETY: con r == 0 la función ha rellenado la estructura.
    (r == 0).then(|| unsafe { info.assume_init() }.ri_phys_footprint)
}

#[cfg(target_os = "linux")]
pub fn de_proceso(pid: u32) -> Option<u64> {
    let estado = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let linea = estado.lines().find(|l| l.starts_with("VmRSS:"))?;
    let kb: u64 = linea.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

// TODO: Windows (GetProcessMemoryInfo, conjunto de trabajo privado).
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn de_proceso(_pid: u32) -> Option<u64> {
    None
}

/// "52 MB".
pub fn texto(bytes: u64) -> String {
    format!("{} MB", (bytes + 512 * 1024) / (1024 * 1024))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_propia_app_gasta_algo() {
        if cfg!(any(target_os = "macos", target_os = "linux")) {
            let bytes = de_proceso(std::process::id()).expect("memoria del propio proceso");
            assert!(bytes > 1024 * 1024, "{bytes}");
        }
        assert_eq!(texto(52 * 1024 * 1024 + 100), "52 MB");
    }
}
