use serde::Serialize;
use std::ptr;
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_MANAGER_CONNECT,
    SC_STATUS_PROCESS_INFO, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_STATUS_PROCESS,
    SERVICE_STOPPED,
};

#[derive(Debug, Clone, Serialize)]
pub struct ServiceStatus {
    pub name: String,
    pub exists: bool,
    pub state: &'static str,
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Read-only query of a Windows Service state. Requires no elevation.
pub fn query_service(name: &str) -> ServiceStatus {
    let scm = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) };
    if scm.is_null() {
        return ServiceStatus {
            name: name.to_string(),
            exists: false,
            state: "scm_unavailable",
        };
    }

    let wname = to_wide(name);
    let svc = unsafe { OpenServiceW(scm, wname.as_ptr(), SERVICE_QUERY_STATUS) };
    if svc.is_null() {
        unsafe { CloseServiceHandle(scm) };
        return ServiceStatus {
            name: name.to_string(),
            exists: false,
            state: "not_installed",
        };
    }

    let mut ssp: SERVICE_STATUS_PROCESS = unsafe { std::mem::zeroed() };
    let mut needed: u32 = 0;
    let ok = unsafe {
        QueryServiceStatusEx(
            svc,
            SC_STATUS_PROCESS_INFO,
            &mut ssp as *mut SERVICE_STATUS_PROCESS as *mut u8,
            std::mem::size_of::<SERVICE_STATUS_PROCESS>() as u32,
            &mut needed,
        )
    };

    unsafe {
        CloseServiceHandle(svc);
        CloseServiceHandle(scm);
    }

    let state = if ok == 0 {
        "query_failed"
    } else {
        match ssp.dwCurrentState {
            SERVICE_RUNNING => "running",
            SERVICE_STOPPED => "stopped",
            _ => "transitioning",
        }
    };

    ServiceStatus {
        name: name.to_string(),
        exists: true,
        state,
    }
}
