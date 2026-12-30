use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use vr_pulse_core::error::DomainError;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn open_path_in_default_app(path: &Path) -> Result<(), DomainError> {
    Command::new("cmd.exe")
        .args(["/C", "start", ""])
        .arg(path)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|err| DomainError::Config(format!("failed opening {}: {err}", path.display())))?;
    Ok(())
}
