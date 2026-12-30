use std::time::{SystemTime, UNIX_EPOCH};
use vr_pulse_core::ports::{ClockPort, SystemTelemetryPort, TelemetrySnapshot};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, K32EmptyWorkingSet, PROCESS_MEMORY_COUNTERS,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetCurrentProcess;

pub fn trim_working_set() {
    let _ = unsafe { K32EmptyWorkingSet(GetCurrentProcess()) };
}

pub struct WinTelemetryAdapter;

impl SystemTelemetryPort for WinTelemetryAdapter {
    fn sample(&self, wifi_bg_scan_blocked: bool) -> TelemetrySnapshot {
        let mut mem_status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        let free_ram_gb = if unsafe { GlobalMemoryStatusEx(&mut mem_status) }.is_ok() {
            (mem_status.ullAvailPhys as f64 / 1_073_741_824.0) as f32
        } else {
            0.0
        };

        let mut proc_mem = PROCESS_MEMORY_COUNTERS::default();
        let app_ram_mb = if unsafe {
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut proc_mem,
                std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            )
        }
        .is_ok()
        {
            (proc_mem.WorkingSetSize as f64 / 1_048_576.0) as f32
        } else {
            0.0
        };

        TelemetrySnapshot {
            free_ram_gb,
            app_ram_mb,
            wifi_bg_scan_blocked,
        }
    }
}

pub struct SystemClock;

impl ClockPort for SystemClock {
    fn now_epoch_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
}
