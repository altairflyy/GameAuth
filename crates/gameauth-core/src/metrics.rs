use crate::process::{list_processes, ProcessEntry};
use crate::{now_unix_ms, ProcessRole, Result};
use serde::Serialize;
use std::collections::BTreeMap;
use std::mem::{size_of, zeroed};
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
use windows_sys::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

#[derive(Debug, Clone, Serialize)]
pub struct ProcessMetric {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub role: ProcessRole,
    pub private_bytes: u64,
    pub working_set_bytes: u64,
    pub threads: u32,
    pub cpu_time_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RoleSummary {
    pub role: String,
    pub count: usize,
    pub private_mb: f64,
    pub working_set_mb: f64,
    pub threads: u32,
    pub cpu_time_s: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SnapshotReport {
    pub ts_ms: u64,
    pub processes: Vec<ProcessMetric>,
    pub by_role: Vec<RoleSummary>,
    pub note: &'static str,
}

pub fn sample_pid(pid: u32) -> Option<(u64, u64, u64)> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }

    let mut pmc: PROCESS_MEMORY_COUNTERS_EX = unsafe { zeroed() };
    pmc.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let mem_ok = unsafe {
        K32GetProcessMemoryInfo(
            handle,
            &mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX as *mut PROCESS_MEMORY_COUNTERS,
            pmc.cb,
        )
    } != 0;

    let mut create: FILETIME = unsafe { zeroed() };
    let mut exit: FILETIME = unsafe { zeroed() };
    let mut kernel: FILETIME = unsafe { zeroed() };
    let mut user: FILETIME = unsafe { zeroed() };
    let cpu_ok = unsafe { GetProcessTimes(handle, &mut create, &mut exit, &mut kernel, &mut user) } != 0;

    unsafe { CloseHandle(handle) };

    if !mem_ok {
        return None;
    }
    let cpu_100ns = if cpu_ok {
        ft_to_u64(kernel).saturating_add(ft_to_u64(user))
    } else {
        0
    };
    Some((
        pmc.PrivateUsage as u64,
        pmc.WorkingSetSize as u64,
        cpu_100ns / 10_000,
    ))
}

fn ft_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

pub fn sample_filtered<F>(predicate: F) -> Result<SnapshotReport>
where
    F: Fn(&ProcessEntry) -> bool,
{
    let procs = list_processes()?;
    let mut metrics = Vec::new();
    let mut agg: BTreeMap<String, (usize, u64, u64, u32, u64)> = BTreeMap::new();

    for p in procs.into_iter().filter(predicate) {
        let (priv_b, ws_b, cpu_ms) = sample_pid(p.pid).unwrap_or((0, 0, 0));
        let key = p.role.label().to_string();
        let entry = agg.entry(key).or_insert((0, 0, 0, 0, 0));
        entry.0 += 1;
        entry.1 += priv_b;
        entry.2 += ws_b;
        entry.3 += p.threads;
        entry.4 += cpu_ms;

        metrics.push(ProcessMetric {
            pid: p.pid,
            ppid: p.ppid,
            name: p.name,
            role: p.role,
            private_bytes: priv_b,
            working_set_bytes: ws_b,
            threads: p.threads,
            cpu_time_ms: cpu_ms,
        });
    }

    let by_role = agg
        .into_iter()
        .map(|(role, (count, priv_b, ws_b, threads, cpu_ms))| RoleSummary {
            role,
            count,
            private_mb: round1(priv_b as f64 / 1_048_576.0),
            working_set_mb: round1(ws_b as f64 / 1_048_576.0),
            threads,
            cpu_time_s: round1(cpu_ms as f64 / 1000.0),
        })
        .collect();

    Ok(SnapshotReport {
        ts_ms: now_unix_ms(),
        processes: metrics,
        by_role,
        note: "private_mb is exclusive committed private memory; working_set_mb includes shared pages and must not be summed as exclusive RAM.",
    })
}

pub fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub fn sample_self() -> Option<ProcessMetric> {
    let pid = std::process::id();
    let (priv_b, ws_b, cpu_ms) = sample_pid(pid)?;
    Some(ProcessMetric {
        pid,
        ppid: 0,
        name: "gameauth.exe".to_string(),
        role: ProcessRole::GameAuthRuntime,
        private_bytes: priv_b,
        working_set_bytes: ws_b,
        threads: 1,
        cpu_time_ms: cpu_ms,
    })
}
