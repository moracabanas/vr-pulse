use std::env;
use std::fs;
use std::os::windows::process::CommandExt;
use std::process::Command;
use vr_pulse_core::error::DomainError;
use vr_pulse_core::ports::AutostartPort;

const TASK_NAME: &str = "VRPulseAutostart";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct WinAutostartAdapter;

fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn build_task_xml(exe_path: &str) -> String {
    let escaped = xml_escape(exe_path);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n\
<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\n\
  <RegistrationInfo>\r\n\
    <Description>VR Pulse elevated tray autostart</Description>\r\n\
  </RegistrationInfo>\r\n\
  <Triggers>\r\n\
    <LogonTrigger>\r\n\
      <Enabled>true</Enabled>\r\n\
    </LogonTrigger>\r\n\
  </Triggers>\r\n\
  <Principals>\r\n\
    <Principal id=\"Author\">\r\n\
      <LogonType>InteractiveToken</LogonType>\r\n\
      <RunLevel>HighestAvailable</RunLevel>\r\n\
    </Principal>\r\n\
  </Principals>\r\n\
  <Settings>\r\n\
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\r\n\
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\r\n\
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\r\n\
    <AllowHardTerminate>true</AllowHardTerminate>\r\n\
    <StartWhenAvailable>true</StartWhenAvailable>\r\n\
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>\r\n\
    <AllowStartOnDemand>true</AllowStartOnDemand>\r\n\
    <Enabled>true</Enabled>\r\n\
    <Hidden>false</Hidden>\r\n\
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\r\n\
    <Priority>7</Priority>\r\n\
  </Settings>\r\n\
  <Actions Context=\"Author\">\r\n\
    <Exec>\r\n\
      <Command>{escaped}</Command>\r\n\
    </Exec>\r\n\
  </Actions>\r\n\
</Task>\r\n"
    )
}

fn encode_utf16le_bom(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(2 + text.len() * 2);
    bytes.push(0xFF);
    bytes.push(0xFE);
    for unit in text.encode_utf16() {
        let pair = unit.to_le_bytes();
        bytes.push(pair[0]);
        bytes.push(pair[1]);
    }
    bytes
}

impl AutostartPort for WinAutostartAdapter {
    fn is_enabled(&self) -> Result<bool, DomainError> {
        let output = Command::new("schtasks.exe")
            .args(["/Query", "/TN", TASK_NAME])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|err| DomainError::Autostart(format!("schtasks query failed: {err}")))?;
        Ok(output.status.success())
    }

    fn set_enabled(&self, enabled: bool) -> Result<(), DomainError> {
        if !enabled {
            let _ = Command::new("schtasks.exe")
                .args(["/Delete", "/TN", TASK_NAME, "/F"])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
            return Ok(());
        }
        let exe = env::current_exe()
            .map_err(|err| DomainError::Autostart(format!("current_exe failed: {err}")))?;
        let exe_str = exe.to_string_lossy();
        let xml_path = env::temp_dir().join("vr-pulse-autostart-task.xml");
        let xml_bytes = encode_utf16le_bom(&build_task_xml(&exe_str));
        fs::write(&xml_path, xml_bytes)
            .map_err(|err| DomainError::Autostart(format!("writing task xml failed: {err}")))?;
        let output = Command::new("schtasks.exe")
            .args(["/Create", "/TN", TASK_NAME, "/XML"])
            .arg(&xml_path)
            .arg("/F")
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|err| DomainError::Autostart(format!("schtasks create failed: {err}")))?;
        let _ = fs::remove_file(&xml_path);
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(DomainError::Autostart(format!(
                "schtasks create failed: {stderr}"
            )));
        }
        Ok(())
    }
}
