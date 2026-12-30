use crate::process::{
    HandleGuard, RunningProcess, from_wide_null, list_running_processes, query_process_image_path,
    to_wide_null, working_set_bytes,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use vr_pulse_core::catalog::{CatalogEntry, TargetRef};
use vr_pulse_core::error::DomainError;
use vr_pulse_core::ports::CatalogPort;
use windows::Win32::Foundation::{ERROR_MORE_DATA, RPC_E_CHANGED_MODE};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoUninitialize, IPersistFile, STGM_READ,
};
use windows::Win32::System::Services::{
    CloseServiceHandle, ENUM_SERVICE_STATUS_PROCESSW, EnumServicesStatusExW, OpenSCManagerW,
    SC_ENUM_PROCESS_INFO, SC_HANDLE, SC_MANAGER_CONNECT, SC_MANAGER_ENUMERATE_SERVICE,
    SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_STATE_ALL, SERVICE_STOPPED, SERVICE_WIN32,
};
use windows::Win32::System::SystemInformation::GetWindowsDirectoryW;
use windows::Win32::System::SystemServices::{SERVICE_USER_SERVICE, SERVICE_USERSERVICE_INSTANCE};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{Interface, PCWSTR};

const SERVICE_BUFFER_BYTES: usize = 256 * 1024;
const MAX_SHORTCUT_DEPTH: usize = 8;
const START_MENU_SUBDIR: &str = r"Microsoft\Windows\Start Menu\Programs";
const UNINSTALLER_MARKERS: &[&str] = &["uninstall", "unins", "desinstal"];
const SCRIPT_HOSTS: &[&str] = &[
    "java.exe",
    "javaw.exe",
    "node.exe",
    "pwsh.exe",
    "python.exe",
    "pythonw.exe",
];

#[derive(Default)]
pub struct WinCatalogAdapter {
    descriptions: Mutex<HashMap<String, Option<String>>>,
    start_menu_dirs: Option<Vec<PathBuf>>,
}

impl WinCatalogAdapter {
    pub fn with_start_menu_dirs(start_menu_dirs: Vec<PathBuf>) -> Self {
        Self {
            descriptions: Mutex::default(),
            start_menu_dirs: Some(start_menu_dirs),
        }
    }

    fn description_of(&self, path: &str) -> Option<String> {
        let key = path.to_lowercase();
        let cached = self
            .descriptions
            .lock()
            .ok()
            .and_then(|cache| cache.get(&key).cloned());
        if let Some(description) = cached {
            return description;
        }
        let description = read_file_description(path);
        if let Ok(mut cache) = self.descriptions.lock() {
            cache.insert(key, description.clone());
        }
        description
    }

    fn app_entry(&self, group: AppGroup) -> CatalogEntry {
        let mut memory_bytes = 0;
        let mut path = None;
        for pid in &group.pids {
            if let Ok(handle) =
                unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, *pid) }
            {
                let handle = HandleGuard(handle);
                memory_bytes += working_set_bytes(handle.0);
                path = path.or_else(|| query_process_image_path(handle.0));
            }
        }
        let display_name = path
            .and_then(|path| self.description_of(&path))
            .unwrap_or_else(|| exe_stem(&group.name).to_owned());
        CatalogEntry {
            display_name,
            running: true,
            instances: group.pids.len() as u32,
            memory_bytes,
            target: TargetRef::app(group.name),
        }
    }
}

impl CatalogPort for WinCatalogAdapter {
    fn services(&self) -> Result<Vec<CatalogEntry>, DomainError> {
        let records = enumerate_services()?;
        Ok(service_entries(&records, |pid| {
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
                .map(|handle| working_set_bytes(HandleGuard(handle).0))
                .unwrap_or(0)
        }))
    }

    fn running_apps(&self) -> Result<Vec<CatalogEntry>, DomainError> {
        let hosts = service_host_pids(&enumerate_services()?);
        let processes = list_running_processes()?;
        Ok(group_apps(processes, &hosts, std::process::id())
            .into_iter()
            .map(|group| self.app_entry(group))
            .collect())
    }

    fn installed_apps(&self) -> Result<Vec<CatalogEntry>, DomainError> {
        let _apartment = ComApartment::enter()?;
        let dirs = self
            .start_menu_dirs
            .clone()
            .unwrap_or_else(default_start_menu_dirs);
        let mut links = Vec::new();
        for dir in &dirs {
            collect_shortcuts(dir, 0, &mut links);
        }
        let windows_dir = windows_directory();
        let candidates = links
            .iter()
            .filter_map(|link| read_shortcut(link))
            .filter_map(|shortcut| installed_candidate(shortcut, &windows_dir));
        let hosts = service_host_pids(&enumerate_services()?);
        let host_names = names_of(&list_running_processes()?, &hosts);
        Ok(without_service_hosts(
            installed_entries(candidates),
            &host_names,
        ))
    }
}

struct ServiceRecord {
    name: String,
    display_name: String,
    service_type: u32,
    state: u32,
    pid: u32,
}

struct ScmGuard(SC_HANDLE);

impl Drop for ScmGuard {
    fn drop(&mut self) {
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

fn service_failure(detail: String) -> DomainError {
    DomainError::Service {
        service: "*".to_owned(),
        detail,
    }
}

fn enumerate_services() -> Result<Vec<ServiceRecord>, DomainError> {
    let scm = unsafe {
        OpenSCManagerW(
            PCWSTR::null(),
            PCWSTR::null(),
            SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE,
        )
    }
    .map_err(|err| service_failure(format!("OpenSCManagerW failed: {err}")))?;
    let scm = ScmGuard(scm);
    let mut buffer = vec![0u64; SERVICE_BUFFER_BYTES / std::mem::size_of::<u64>()];
    let mut resume = 0u32;
    let mut records = Vec::new();
    loop {
        let mut needed = 0u32;
        let mut returned = 0u32;
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(
                buffer.as_mut_ptr().cast::<u8>(),
                std::mem::size_of_val(buffer.as_slice()),
            )
        };
        let outcome = unsafe {
            EnumServicesStatusExW(
                scm.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                Some(bytes),
                &mut needed,
                &mut returned,
                Some(&mut resume),
                PCWSTR::null(),
            )
        };
        let has_more = match outcome {
            Ok(()) => false,
            Err(err) if err.code() == ERROR_MORE_DATA.to_hresult() => true,
            Err(err) => {
                return Err(service_failure(format!(
                    "EnumServicesStatusExW failed: {err}"
                )));
            }
        };
        let entries = unsafe {
            std::slice::from_raw_parts(
                buffer.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                returned as usize,
            )
        };
        records.extend(entries.iter().map(|entry| ServiceRecord {
            name: unsafe { entry.lpServiceName.to_string() }.unwrap_or_default(),
            display_name: unsafe { entry.lpDisplayName.to_string() }.unwrap_or_default(),
            service_type: entry.ServiceStatusProcess.dwServiceType.0,
            state: entry.ServiceStatusProcess.dwCurrentState.0,
            pid: entry.ServiceStatusProcess.dwProcessId,
        }));
        if !has_more {
            return Ok(records);
        }
        if returned == 0 {
            let words = (needed as usize).div_ceil(std::mem::size_of::<u64>());
            if words <= buffer.len() {
                return Err(service_failure(
                    "EnumServicesStatusExW made no progress".to_owned(),
                ));
            }
            buffer.resize(words, 0);
        }
    }
}

fn is_per_user(service_type: u32) -> bool {
    service_type & (SERVICE_USER_SERVICE | SERVICE_USERSERVICE_INSTANCE) != 0
}

fn service_host_pids(records: &[ServiceRecord]) -> HashSet<u32> {
    records
        .iter()
        .filter(|record| record.state != SERVICE_STOPPED.0 && record.pid != 0)
        .map(|record| record.pid)
        .collect()
}

fn service_entries(records: &[ServiceRecord], memory_of: impl Fn(u32) -> u64) -> Vec<CatalogEntry> {
    let mut hosted: HashMap<u32, usize> = HashMap::new();
    for record in records.iter().filter(|record| record.pid != 0) {
        *hosted.entry(record.pid).or_default() += 1;
    }
    let mut seen = HashSet::new();
    records
        .iter()
        .filter(|record| !record.name.is_empty() && !is_per_user(record.service_type))
        .filter(|record| seen.insert(record.name.to_lowercase()))
        .map(|record| {
            let running =
                record.state == SERVICE_RUNNING.0 || record.state == SERVICE_START_PENDING.0;
            let display_name = match record.display_name.trim() {
                "" => record.name.clone(),
                name => name.to_owned(),
            };
            let memory_bytes = if running && hosted.get(&record.pid) == Some(&1) {
                memory_of(record.pid)
            } else {
                0
            };
            CatalogEntry {
                target: TargetRef::service(record.name.clone()),
                display_name,
                running,
                instances: u32::from(running),
                memory_bytes,
            }
        })
        .collect()
}

fn names_of(processes: &[RunningProcess], pids: &HashSet<u32>) -> HashSet<String> {
    processes
        .iter()
        .filter(|process| pids.contains(&process.pid))
        .map(|process| process.exe_name.to_lowercase())
        .collect()
}

fn without_service_hosts(
    entries: Vec<CatalogEntry>,
    host_names: &HashSet<String>,
) -> Vec<CatalogEntry> {
    entries
        .into_iter()
        .filter(|entry| !host_names.contains(&entry.target.id.to_lowercase()))
        .collect()
}

struct AppGroup {
    name: String,
    pids: Vec<u32>,
}

fn group_apps(
    processes: Vec<RunningProcess>,
    service_hosts: &HashSet<u32>,
    own_pid: u32,
) -> Vec<AppGroup> {
    let mut groups: BTreeMap<String, AppGroup> = BTreeMap::new();
    let mut excluded = HashSet::new();
    for process in processes {
        if process.pid == 0 || process.pid == 4 || process.exe_name.is_empty() {
            continue;
        }
        let key = process.exe_name.to_lowercase();
        if process.pid == own_pid || service_hosts.contains(&process.pid) {
            excluded.insert(key.clone());
        }
        groups
            .entry(key)
            .or_insert_with(|| AppGroup {
                name: process.exe_name,
                pids: Vec::new(),
            })
            .pids
            .push(process.pid);
    }
    groups
        .into_iter()
        .filter(|(key, _)| !excluded.contains(key))
        .map(|(_, group)| group)
        .collect()
}

fn exe_stem(name: &str) -> &str {
    name.len()
        .checked_sub(4)
        .and_then(|split| name.split_at_checked(split))
        .filter(|(_, extension)| extension.eq_ignore_ascii_case(".exe"))
        .map_or(name, |(stem, _)| stem)
}

fn version_value(block: &[u32], query: &str) -> Option<(*const u16, usize)> {
    let query = to_wide_null(query);
    let mut value: *mut c_void = std::ptr::null_mut();
    let mut len = 0u32;
    let found = unsafe {
        VerQueryValueW(
            block.as_ptr().cast(),
            PCWSTR(query.as_ptr()),
            &mut value,
            &mut len,
        )
    };
    (found.as_bool() && !value.is_null() && len > 0)
        .then(|| (value.cast_const().cast(), len as usize))
}

fn read_file_description(path: &str) -> Option<String> {
    let wide = to_wide_null(path);
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), None) };
    if size == 0 {
        return None;
    }
    let mut block = vec![0u32; (size as usize).div_ceil(std::mem::size_of::<u32>())];
    unsafe { GetFileVersionInfoW(PCWSTR(wide.as_ptr()), 0, size, block.as_mut_ptr().cast()) }
        .ok()?;
    let translation = version_value(&block, r"\VarFileInfo\Translation")
        .filter(|(_, bytes)| *bytes >= 4)
        .map(|(value, _)| unsafe { (value.read_unaligned(), value.add(1).read_unaligned()) });
    translation
        .into_iter()
        .chain([(0x0409, 0x04b0), (0x0409, 0x04e4), (0x0000, 0x04b0)])
        .find_map(|(language, codepage)| {
            let query = format!(r"\StringFileInfo\{language:04x}{codepage:04x}\FileDescription");
            let (value, len) = version_value(&block, &query)?;
            let text = unsafe { std::slice::from_raw_parts(value, len) };
            let description = from_wide_null(text).trim().to_owned();
            (!description.is_empty()).then_some(description)
        })
}

struct ComApartment {
    owned: bool,
}

impl ComApartment {
    fn enter() -> Result<Self, DomainError> {
        let status =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        if status == RPC_E_CHANGED_MODE {
            return Ok(Self { owned: false });
        }
        status.ok().map_err(|err| DomainError::Process {
            process: "*".to_owned(),
            detail: format!("CoInitializeEx failed: {err}"),
        })?;
        Ok(Self { owned: true })
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.owned {
            unsafe { CoUninitialize() };
        }
    }
}

fn default_start_menu_dirs() -> Vec<PathBuf> {
    ["ProgramData", "APPDATA"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|root| PathBuf::from(root).join(START_MENU_SUBDIR))
        .collect()
}

fn windows_directory() -> String {
    let mut buffer = vec![0u16; 32 * 1024];
    let len = unsafe { GetWindowsDirectoryW(Some(&mut buffer)) } as usize;
    String::from_utf16_lossy(buffer.get(..len).unwrap_or_default())
}

fn collect_shortcuts(dir: &Path, depth: usize, links: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            if depth < MAX_SHORTCUT_DEPTH {
                collect_shortcuts(&path, depth + 1, links);
            }
        } else if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
        {
            links.push(path);
        }
    }
}

struct Shortcut {
    name: String,
    target: String,
    arguments: String,
}

fn read_shortcut(path: &Path) -> Option<Shortcut> {
    let name = path.file_stem()?.to_string_lossy().trim().to_owned();
    let wide = to_wide_null(path);
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let file: IPersistFile = link.cast().ok()?;
    unsafe { file.Load(PCWSTR(wide.as_ptr()), STGM_READ) }.ok()?;
    let mut target = vec![0u16; 32 * 1024];
    unsafe { link.GetPath(&mut target, std::ptr::null_mut(), 0) }.ok()?;
    let mut arguments = vec![0u16; 32 * 1024];
    unsafe { link.GetArguments(&mut arguments) }.ok()?;
    Some(Shortcut {
        name,
        target: from_wide_null(&target),
        arguments: from_wide_null(&arguments),
    })
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn is_exe(name: &str) -> bool {
    exe_stem(name) != name && !exe_stem(name).is_empty()
}

fn is_inside(path: &str, directory: &str) -> bool {
    !directory.is_empty()
        && path
            .to_lowercase()
            .strip_prefix(&directory.trim_end_matches('\\').to_lowercase())
            .is_some_and(|rest| rest.starts_with('\\'))
}

fn split_arguments(arguments: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for c in arguments.chars() {
        if c == '"' {
            quoted = !quoted;
        } else if c.is_whitespace() && !quoted {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        } else {
            current.push(c);
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn squirrel_target(tokens: &[String]) -> Option<String> {
    tokens.iter().enumerate().find_map(|(index, token)| {
        let (flag, inline) = match token.split_once('=') {
            Some((flag, value)) => (flag, Some(value)),
            None => (token.as_str(), None),
        };
        if !flag.eq_ignore_ascii_case("--processStart")
            && !flag.eq_ignore_ascii_case("--processStartAndWait")
        {
            return None;
        }
        inline
            .or_else(|| tokens.get(index + 1).map(String::as_str))
            .map(|value| file_name(value).to_owned())
    })
}

fn launched_executable(exe: &str, arguments: &str) -> Option<String> {
    let tokens = split_arguments(arguments);
    if let Some(target) = squirrel_target(&tokens) {
        return is_exe(&target).then_some(target);
    }
    if exe.eq_ignore_ascii_case("update.exe") {
        return None;
    }
    let wraps_something_else = tokens.iter().any(|token| {
        let token = token.to_ascii_lowercase();
        token == "-applaunch"
            || token == "-jar"
            || token.starts_with("--app-id")
            || token.starts_with("--app=")
            || token.starts_with("--launch-product")
    });
    let runs_script = !tokens.is_empty()
        && SCRIPT_HOSTS
            .iter()
            .any(|host| host.eq_ignore_ascii_case(exe));
    (!wraps_something_else && !runs_script).then(|| exe.to_owned())
}

fn is_uninstaller(name: &str) -> bool {
    let lower = name.to_lowercase();
    UNINSTALLER_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
}

struct InstalledCandidate {
    exe: String,
    name: String,
}

fn installed_candidate(shortcut: Shortcut, windows_dir: &str) -> Option<InstalledCandidate> {
    let exe = file_name(&shortcut.target);
    if !is_exe(exe) || is_inside(&shortcut.target, windows_dir) {
        return None;
    }
    let launched = launched_executable(exe, &shortcut.arguments)?;
    if [shortcut.name.as_str(), exe, launched.as_str()]
        .iter()
        .any(|text| is_uninstaller(text))
    {
        return None;
    }
    Some(InstalledCandidate {
        exe: launched,
        name: shortcut.name,
    })
}

fn installed_entries(candidates: impl Iterator<Item = InstalledCandidate>) -> Vec<CatalogEntry> {
    let mut by_exe: BTreeMap<String, InstalledCandidate> = BTreeMap::new();
    for candidate in candidates {
        let key = candidate.exe.to_lowercase();
        let preferred = by_exe.get(&key).is_none_or(|current| {
            (candidate.name.chars().count(), &candidate.name)
                < (current.name.chars().count(), &current.name)
        });
        if preferred {
            by_exe.insert(key, candidate);
        }
    }
    by_exe
        .into_values()
        .map(|candidate| CatalogEntry {
            target: TargetRef::app(candidate.exe),
            display_name: candidate.name,
            running: false,
            instances: 0,
            memory_bytes: 0,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_apps_that_host_a_running_service_are_dropped() {
        let process = |pid, name: &str| RunningProcess {
            pid,
            exe_name: name.to_owned(),
        };
        let processes = [process(10, "Host.exe"), process(11, "Editor.exe")];
        let hosts = names_of(&processes, &HashSet::from([10]));
        let entry = |id: &str| CatalogEntry {
            target: TargetRef::app(id),
            display_name: id.to_owned(),
            running: false,
            instances: 0,
            memory_bytes: 0,
        };
        let kept = without_service_hosts(vec![entry("HOST.EXE"), entry("editor.exe")], &hosts);
        assert_eq!(kept, [entry("editor.exe")]);
    }

    fn record(name: &str, state: u32, pid: u32, service_type: u32) -> ServiceRecord {
        ServiceRecord {
            name: name.to_owned(),
            display_name: String::new(),
            service_type,
            state,
            pid,
        }
    }

    fn process(pid: u32, name: &str) -> RunningProcess {
        RunningProcess {
            pid,
            exe_name: name.to_owned(),
        }
    }

    #[test]
    fn live_services_contain_a_running_rpcss_without_duplicates() {
        let services = WinCatalogAdapter::default().services().unwrap();
        let rpc = services
            .iter()
            .find(|entry| entry.target.id.eq_ignore_ascii_case("RpcSs"))
            .unwrap();
        assert!(rpc.running);
        assert_eq!(rpc.instances, 1);
        assert!(!rpc.display_name.is_empty());
        let unique: HashSet<String> = services
            .iter()
            .map(|entry| entry.target.id.to_lowercase())
            .collect();
        assert_eq!(unique.len(), services.len());
        assert!(services.iter().any(|entry| !entry.running));
    }

    #[test]
    fn live_running_apps_never_offer_a_service_host() {
        let records = enumerate_services().unwrap();
        let hosts = service_host_pids(&records);
        let host_names: HashSet<String> = list_running_processes()
            .unwrap()
            .into_iter()
            .filter(|p| hosts.contains(&p.pid))
            .map(|p| p.exe_name.to_lowercase())
            .collect();
        assert!(host_names.contains("svchost.exe"));
        let apps = WinCatalogAdapter::default().running_apps().unwrap();
        assert!(!apps.is_empty());
        assert!(
            apps.iter()
                .all(|app| !host_names.contains(&app.target.id.to_lowercase()))
        );
    }

    #[test]
    fn memory_is_reported_only_for_single_service_hosts() {
        let records = [
            record("Alone", SERVICE_RUNNING.0, 10, 0x10),
            record("SharedA", SERVICE_RUNNING.0, 20, 0x20),
            record("SharedB", SERVICE_RUNNING.0, 20, 0x20),
            record("Down", SERVICE_STOPPED.0, 0, 0x10),
            record("Cdp_1a2b3", SERVICE_RUNNING.0, 30, 0xE0),
            record("CdpTemplate", SERVICE_STOPPED.0, 0, 0x60),
        ];
        let entries = service_entries(&records, |_| 99);
        let summary: Vec<(&str, bool, u64)> = entries
            .iter()
            .map(|e| (e.display_name.as_str(), e.running, e.memory_bytes))
            .collect();
        assert_eq!(
            summary,
            [
                ("Alone", true, 99),
                ("SharedA", true, 0),
                ("SharedB", true, 0),
                ("Down", false, 0),
            ]
        );
        assert_eq!(service_host_pids(&records), HashSet::from([10, 20, 30]));
    }

    #[test]
    fn apps_group_by_name_and_drop_whole_service_host_names() {
        let groups = group_apps(
            vec![
                process(0, "[System Process]"),
                process(4, "System"),
                process(10, "Chat.exe"),
                process(11, "chat.exe"),
                process(20, "tool.exe"),
                process(21, "tool.exe"),
                process(30, "me.exe"),
            ],
            &HashSet::from([21]),
            30,
        );
        let summary: Vec<(&str, usize)> = groups
            .iter()
            .map(|g| (g.name.as_str(), g.pids.len()))
            .collect();
        assert_eq!(summary, [("Chat.exe", 2)]);
    }

    #[test]
    fn exe_suffix_is_stripped_case_insensitively() {
        assert_eq!(exe_stem("Steam.EXE"), "Steam");
        assert_eq!(exe_stem("Registry"), "Registry");
        assert_eq!(exe_stem("ñ"), "ñ");
    }

    #[test]
    fn version_description_is_read_from_a_system_binary() {
        let path = format!(r"{}\System32\cmd.exe", windows_directory());
        assert!(read_file_description(&path).is_some());
    }

    #[test]
    fn launcher_arguments_are_interpreted() {
        let launched = |exe, args| launched_executable(exe, args);
        assert_eq!(
            launched("Update.exe", "--processStart Discord.exe"),
            Some("Discord.exe".to_owned())
        );
        assert_eq!(
            launched("Update.exe", "--processStart=\"My App.exe\""),
            Some("My App.exe".to_owned())
        );
        assert_eq!(launched("Update.exe", ""), None);
        assert_eq!(launched("chrome_proxy.exe", "--app-id=abc"), None);
        assert_eq!(launched("steam.exe", "-applaunch 620"), None);
        assert_eq!(
            launched("RiotClientServices.exe", "--launch-product=valorant"),
            None
        );
        assert_eq!(launched("pythonw.exe", "tool.py"), None);
        assert_eq!(launched("pythonw.exe", ""), Some("pythonw.exe".to_owned()));
        assert_eq!(launched("app.exe", "--quiet"), Some("app.exe".to_owned()));
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path =
                std::env::temp_dir().join(format!("vrp-links-{}-{stamp}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_shortcut(link_path: &Path, target: &Path, arguments: &str) {
        let link: IShellLinkW =
            unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.unwrap();
        let target = to_wide_null(target);
        let arguments = to_wide_null(arguments);
        let destination = to_wide_null(link_path);
        unsafe {
            link.SetPath(PCWSTR(target.as_ptr())).unwrap();
            link.SetArguments(PCWSTR(arguments.as_ptr())).unwrap();
            let file: IPersistFile = link.cast().unwrap();
            file.Save(PCWSTR(destination.as_ptr()), true).unwrap();
        }
    }

    #[test]
    fn installed_apps_come_from_the_injected_shortcut_folders() {
        let root = TempDir::new();
        let menu = root.0.join("menu");
        let nested = menu.join("Vendor").join("Tools");
        fs::create_dir_all(&nested).unwrap();
        let file = |name: &str| {
            let path = root.0.join(name);
            fs::write(&path, b"stub").unwrap();
            path
        };
        let notepad = PathBuf::from(windows_directory())
            .join("System32")
            .join("notepad.exe");
        {
            let _apartment = ComApartment::enter().unwrap();
            let alpha = file("Alpha.exe");
            write_shortcut(&menu.join("Alpha Editor Pro.lnk"), &alpha, "");
            write_shortcut(&nested.join("Alpha.lnk"), &alpha, "");
            write_shortcut(&menu.join("Uninstall Beta.lnk"), &file("beta.exe"), "");
            write_shortcut(&menu.join("Remove Gamma.lnk"), &file("unins000.exe"), "");
            write_shortcut(&menu.join("Desinstalar.lnk"), &file("delta.exe"), "");
            write_shortcut(
                &nested.join("Discord.lnk"),
                &file("Update.exe"),
                "--processStart Discord.exe",
            );
            write_shortcut(
                &menu.join("Web Mail.lnk"),
                &file("chrome_proxy.exe"),
                "--profile-directory=Default --app-id=abc",
            );
            write_shortcut(&menu.join("Manual.lnk"), &file("manual.pdf"), "");
            write_shortcut(&menu.join("Notepad.lnk"), &notepad, "");
        }
        fs::write(menu.join("Broken.lnk"), b"not a shortcut").unwrap();

        let adapter =
            WinCatalogAdapter::with_start_menu_dirs(vec![menu.clone(), root.0.join("absent")]);
        let apps = adapter.installed_apps().unwrap();
        let summary: Vec<(&str, &str)> = apps
            .iter()
            .map(|a| (a.target.id.as_str(), a.display_name.as_str()))
            .collect();
        assert_eq!(
            summary,
            [("Alpha.exe", "Alpha"), ("Discord.exe", "Discord")]
        );
        assert!(
            apps.iter()
                .all(|a| !a.running && a.instances == 0 && a.memory_bytes == 0)
        );
    }
}
