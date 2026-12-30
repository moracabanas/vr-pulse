use std::ffi::c_void;
use std::ptr;
use std::sync::Mutex;
use vr_pulse_core::error::DomainError;
use vr_pulse_core::ports::{WlanInterfaceSnapshot, WlanPort, WlanSnapshot};
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::NetworkManagement::WiFi::{
    WLAN_INTERFACE_INFO_LIST, WLAN_INTF_OPCODE, WlanCloseHandle, WlanEnumInterfaces,
    WlanFreeMemory, WlanOpenHandle, WlanQueryInterface, WlanSetInterface,
    wlan_intf_opcode_background_scan_enabled, wlan_intf_opcode_media_streaming_mode,
};
use windows::core::GUID;

struct HeldWlanHandle(usize);

impl HeldWlanHandle {
    fn as_handle(&self) -> HANDLE {
        HANDLE(self.0 as *mut c_void)
    }
}

impl Drop for HeldWlanHandle {
    fn drop(&mut self) {
        let handle = self.as_handle();
        if !handle.is_invalid() {
            let _ = unsafe { WlanCloseHandle(handle, None) };
        }
    }
}

pub struct WinWlanAdapter {
    active_session: Mutex<Option<HeldWlanHandle>>,
}

impl Default for WinWlanAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl WinWlanAdapter {
    pub fn new() -> Self {
        Self {
            active_session: Mutex::new(None),
        }
    }
}

struct WlanMemoryGuard(*mut c_void);

impl Drop for WlanMemoryGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WlanFreeMemory(self.0) };
        }
    }
}

fn format_guid(guid: &GUID) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        guid.data1,
        guid.data2,
        guid.data3,
        guid.data4[0],
        guid.data4[1],
        guid.data4[2],
        guid.data4[3],
        guid.data4[4],
        guid.data4[5],
        guid.data4[6],
        guid.data4[7],
    )
}

fn parse_guid(raw: &str) -> Option<GUID> {
    let clean: String = raw.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if clean.len() != 32 {
        return None;
    }
    let d1 = u32::from_str_radix(clean.get(0..8)?, 16).ok()?;
    let d2 = u16::from_str_radix(clean.get(8..12)?, 16).ok()?;
    let d3 = u16::from_str_radix(clean.get(12..16)?, 16).ok()?;
    let mut d4 = [0u8; 8];
    for (idx, slot) in d4.iter_mut().enumerate() {
        let start = 16 + idx * 2;
        *slot = u8::from_str_radix(clean.get(start..start + 2)?, 16).ok()?;
    }
    Some(GUID {
        data1: d1,
        data2: d2,
        data3: d3,
        data4: d4,
    })
}

fn open_wlan() -> Result<HeldWlanHandle, DomainError> {
    let mut negotiated = 0u32;
    let mut handle = HANDLE::default();
    let rc = unsafe { WlanOpenHandle(2, None, &mut negotiated, &mut handle) };
    if rc != ERROR_SUCCESS.0 {
        return Err(DomainError::Wlan(format!("WlanOpenHandle failed: {rc}")));
    }
    Ok(HeldWlanHandle(handle.0 as usize))
}

fn enumerate_interface_guids(handle: HANDLE) -> Result<Vec<GUID>, DomainError> {
    let mut list_ptr: *mut WLAN_INTERFACE_INFO_LIST = ptr::null_mut();
    let rc = unsafe { WlanEnumInterfaces(handle, None, &mut list_ptr) };
    if rc != ERROR_SUCCESS.0 {
        return Err(DomainError::Wlan(format!(
            "WlanEnumInterfaces failed: {rc}"
        )));
    }
    if list_ptr.is_null() {
        return Ok(Vec::new());
    }
    let _guard = WlanMemoryGuard(list_ptr.cast());
    let count = unsafe { (*list_ptr).dwNumberOfItems } as usize;
    let base_ptr = unsafe { ptr::addr_of!((*list_ptr).InterfaceInfo[0]) };
    let mut guids = Vec::with_capacity(count);
    for idx in 0..count {
        let info = unsafe { ptr::read_unaligned(base_ptr.add(idx)) };
        guids.push(info.InterfaceGuid);
    }
    Ok(guids)
}

fn query_bool_opcode(handle: HANDLE, guid: &GUID, opcode: WLAN_INTF_OPCODE) -> Option<bool> {
    let mut data_size = 0u32;
    let mut data_ptr: *mut c_void = ptr::null_mut();
    let rc = unsafe {
        WlanQueryInterface(
            handle,
            guid,
            opcode,
            None,
            &mut data_size,
            &mut data_ptr,
            None,
        )
    };
    if rc != ERROR_SUCCESS.0 || data_ptr.is_null() {
        return None;
    }
    let _guard = WlanMemoryGuard(data_ptr);
    if (data_size as usize) >= std::mem::size_of::<u32>() {
        let val = unsafe { ptr::read_unaligned(data_ptr.cast::<u32>()) };
        Some(val != 0)
    } else if data_size >= 1 {
        let val = unsafe { ptr::read_unaligned(data_ptr.cast::<u8>()) };
        Some(val != 0)
    } else {
        None
    }
}

fn set_bool_opcode(
    handle: HANDLE,
    guid: &GUID,
    opcode: WLAN_INTF_OPCODE,
    enabled: bool,
) -> Result<(), DomainError> {
    let value: u32 = u32::from(enabled);
    let rc = unsafe {
        WlanSetInterface(
            handle,
            guid,
            opcode,
            std::mem::size_of::<u32>() as u32,
            ptr::addr_of!(value).cast(),
            None,
        )
    };
    if rc != ERROR_SUCCESS.0 {
        return Err(DomainError::Wlan(format!(
            "WlanSetInterface opcode {} failed: {rc}",
            opcode.0
        )));
    }
    Ok(())
}

pub fn query_primary_bg_scan_enabled() -> Result<Option<bool>, DomainError> {
    let handle = open_wlan()?;
    let guids = enumerate_interface_guids(handle.as_handle())?;
    let Some(first) = guids.first() else {
        return Ok(None);
    };
    Ok(query_bool_opcode(
        handle.as_handle(),
        first,
        wlan_intf_opcode_background_scan_enabled,
    ))
}

impl WlanPort for WinWlanAdapter {
    fn apply_vr_low_latency(
        &self,
        disable_bg_scan: bool,
        media_streaming: bool,
    ) -> Result<WlanSnapshot, DomainError> {
        let held = open_wlan()?;
        let raw_handle = held.as_handle();
        let guids = enumerate_interface_guids(raw_handle)?;
        let mut interfaces = Vec::with_capacity(guids.len());
        for guid in guids {
            let previous_bg_scan =
                query_bool_opcode(raw_handle, &guid, wlan_intf_opcode_background_scan_enabled);
            let previous_media_streaming =
                query_bool_opcode(raw_handle, &guid, wlan_intf_opcode_media_streaming_mode);

            if disable_bg_scan {
                set_bool_opcode(
                    raw_handle,
                    &guid,
                    wlan_intf_opcode_background_scan_enabled,
                    false,
                )?;
            }
            if media_streaming {
                let _ = set_bool_opcode(
                    raw_handle,
                    &guid,
                    wlan_intf_opcode_media_streaming_mode,
                    true,
                );
            }

            interfaces.push(WlanInterfaceSnapshot {
                interface_guid: format_guid(&guid),
                previous_bg_scan,
                previous_media_streaming,
            });
        }
        if let Ok(mut guard) = self.active_session.lock() {
            *guard = Some(held);
        }
        Ok(WlanSnapshot { interfaces })
    }

    fn restore(&self, snapshot: &WlanSnapshot) -> Result<(), DomainError> {
        let held_opt = self.active_session.lock().ok().and_then(|mut g| g.take());
        let handle_holder = match held_opt {
            Some(existing) => existing,
            None => open_wlan()?,
        };
        let raw_handle = handle_holder.as_handle();
        for item in &snapshot.interfaces {
            let Some(guid) = parse_guid(&item.interface_guid) else {
                continue;
            };
            let bg = item.previous_bg_scan.unwrap_or(true);
            let streaming = item.previous_media_streaming.unwrap_or(false);
            let _ = set_bool_opcode(
                raw_handle,
                &guid,
                wlan_intf_opcode_media_streaming_mode,
                streaming,
            );
            set_bool_opcode(
                raw_handle,
                &guid,
                wlan_intf_opcode_background_scan_enabled,
                bg,
            )?;
        }
        drop(handle_holder);
        Ok(())
    }

    fn force_restore_defaults(&self) -> Result<(), DomainError> {
        if let Ok(mut guard) = self.active_session.lock() {
            guard.take();
        }
        let handle = open_wlan()?;
        let raw_handle = handle.as_handle();
        let guids = enumerate_interface_guids(raw_handle)?;
        for guid in guids {
            let _ = set_bool_opcode(
                raw_handle,
                &guid,
                wlan_intf_opcode_media_streaming_mode,
                false,
            );
            let _ = set_bool_opcode(
                raw_handle,
                &guid,
                wlan_intf_opcode_background_scan_enabled,
                true,
            );
        }
        Ok(())
    }
}
