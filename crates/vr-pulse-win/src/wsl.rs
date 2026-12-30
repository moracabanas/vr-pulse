use std::os::windows::process::CommandExt;
use std::process::Command;
use vr_pulse_core::error::DomainError;
use vr_pulse_core::ports::WslPort;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct WinWslAdapter;

impl WslPort for WinWslAdapter {
    fn shutdown(&self) -> Result<(), DomainError> {
        let status = Command::new("wsl.exe")
            .arg("--shutdown")
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map_err(|err| DomainError::Wsl(format!("failed launching wsl --shutdown: {err}")))?;
        if !status.success() {
            return Err(DomainError::Wsl(format!(
                "wsl --shutdown exited with {status}"
            )));
        }
        Ok(())
    }
}
