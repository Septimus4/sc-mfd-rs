//! Windows HID: list game controllers, read their buttons and axes, and send the MFD its light command.
use crate::util;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
use windows_sys::Win32::Devices::HumanInterfaceDevice::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;

// ------------------------------------------------------------------------------------------------- devices coming and going

/// When (util::mono) Windows last said a device came or went, in milliseconds; 0 while nobody is listening for it.
static DEVICES_CHANGED_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// After a device came or went, looking for one that's missing goes on this long (a new device takes a moment to be
/// ready); then only every RESCAN_S, in case a change was missed.
const CHANGE_WINDOW_S: f64 = 10.0;
const RESCAN_S: f64 = 30.0;

/// Windows said a device came or went (the tray's window hears it), or someone starts listening for that.
pub fn devices_changed() {
    DEVICES_CHANGED_MS.store((util::mono() * 1000.0) as u64, std::sync::atomic::Ordering::SeqCst);
}

/// Whether to look again for a device that wasn't there when last looked for (at `last`, util::mono): soon after a
/// device came or went, or now and then. Without anyone listening for devices (no tray), always.
pub fn worth_looking(last: f64) -> bool {
    let changed = DEVICES_CHANGED_MS.load(std::sync::atomic::Ordering::SeqCst);
    let now = util::mono();
    changed == 0 || now - changed as f64 / 1000.0 < CHANGE_WINDOW_S || now - last >= RESCAN_S
}

/// Windows device paths of every HID device that's plugged in.
pub fn device_paths() -> Vec<String> {
    let mut guid = unsafe { std::mem::zeroed() };
    unsafe { HidD_GetHidGuid(&mut guid) };
    interface_paths(guid)
}

/// Windows device paths of every device of a kind (its device interface) that's plugged in.
pub fn interface_paths(guid: windows_sys::core::GUID) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let devs =
            SetupDiGetClassDevsW(&guid, std::ptr::null(), std::ptr::null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
        if devs == INVALID_HANDLE_VALUE as HDEVINFO {
            return out;
        }
        let mut i = 0;
        loop {
            let mut iface: SP_DEVICE_INTERFACE_DATA = std::mem::zeroed();
            iface.cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
            if SetupDiEnumDeviceInterfaces(devs, std::ptr::null(), &guid, i, &mut iface) == 0 {
                break;
            }
            i += 1;
            let mut size = 0u32;
            SetupDiGetDeviceInterfaceDetailW(devs, &iface, std::ptr::null_mut(), 0, &mut size, std::ptr::null_mut());
            if size < 8 {
                continue;
            }
            let mut buf = vec![0u8; size as usize];
            let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(devs, &iface, detail, size, std::ptr::null_mut(), std::ptr::null_mut())
                != 0
            {
                let p = buf.as_ptr().add(4) as *const u16;
                let n = (size as usize - 4) / 2;
                out.push(util::from_wide(std::slice::from_raw_parts(p, n)));
            }
        }
        SetupDiDestroyDeviceInfoList(devs);
    }
    out
}

pub fn open(path: &str, access: u32) -> Option<HANDLE> {
    unsafe {
        let w = util::wide(path);
        let h = CreateFileW(
            w.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(h)
        }
    }
}

pub struct Info {
    pub path: String,
    pub vid: u16,
    pub pid: u16,
    pub name: String,
    pub usage_page: u16,
    pub usage: u16,
}

/// What a HID device says about itself, or None if it can't be asked.
pub fn info(path: &str) -> Option<Info> {
    unsafe {
        let h = open(path, 0)?;
        let mut attr: HIDD_ATTRIBUTES = std::mem::zeroed();
        attr.Size = std::mem::size_of::<HIDD_ATTRIBUTES>() as u32;
        let ok = HidD_GetAttributes(h, &mut attr) != 0;
        let mut name = [0u16; 128];
        HidD_GetProductString(h, name.as_mut_ptr() as _, 256);
        let mut pre: PHIDP_PREPARSED_DATA = 0;
        let mut caps: HIDP_CAPS = std::mem::zeroed();
        if HidD_GetPreparsedData(h, &mut pre) != 0 {
            HidP_GetCaps(pre, &mut caps);
            HidD_FreePreparsedData(pre);
        }
        CloseHandle(h);
        if !ok {
            return None;
        }
        Some(Info {
            path: path.to_string(),
            vid: attr.VendorID,
            pid: attr.ProductID,
            name: util::from_wide(&name),
            usage_page: caps.UsagePage,
            usage: caps.Usage,
        })
    }
}

/// Game controllers: joysticks, gamepads and multi-axis controllers.
pub fn controllers() -> Vec<Info> {
    device_paths()
        .iter()
        .filter_map(|p| info(p))
        .filter(|i| i.usage_page == 1 && matches!(i.usage, 4 | 5 | 8))
        .collect()
}

/// An open controller, read on its own thread.
pub struct Reader {
    pub handle: HANDLE,
    pre: PHIDP_PREPARSED_DATA,
    report_len: usize,
    value_caps: Vec<HIDP_VALUE_CAPS>,
    pub buttons: usize,
    /// report IDs already logged as skipped (each is logged once, the MFD sends one every few seconds)
    skipped: Vec<u8>,
}

unsafe impl Send for Reader {}

impl Reader {
    pub fn open(path: &str) -> Option<Reader> {
        unsafe {
            let h = open(path, GENERIC_READ | GENERIC_WRITE).or_else(|| open(path, GENERIC_READ))?;
            let mut pre: PHIDP_PREPARSED_DATA = 0;
            if HidD_GetPreparsedData(h, &mut pre) == 0 {
                CloseHandle(h);
                return None;
            }
            let mut caps: HIDP_CAPS = std::mem::zeroed();
            HidP_GetCaps(pre, &mut caps);
            let mut n = caps.NumberInputValueCaps;
            let mut vc: Vec<HIDP_VALUE_CAPS> = vec![std::mem::zeroed(); n as usize];
            if n > 0 {
                HidP_GetValueCaps(HidP_Input, vc.as_mut_ptr(), &mut n, pre);
                vc.truncate(n as usize);
            }
            // axes in usage order, as Windows lists them; hat switches and anything not on the desktop page left out
            vc.retain(|c| c.UsagePage == 1 && c.IsRange == 0 && (0x30..=0x38).contains(&c.Anonymous.NotRange.Usage));
            vc.sort_by_key(|c| c.Anonymous.NotRange.Usage);
            let mut bn = caps.NumberInputButtonCaps;
            let mut bc: Vec<HIDP_BUTTON_CAPS> = vec![std::mem::zeroed(); bn as usize];
            let mut buttons = 0usize;
            if bn > 0 {
                HidP_GetButtonCaps(HidP_Input, bc.as_mut_ptr(), &mut bn, pre);
                for c in &bc[..bn as usize] {
                    if c.UsagePage == 9 {
                        let max = if c.IsRange != 0 { c.Anonymous.Range.UsageMax } else { c.Anonymous.NotRange.Usage };
                        buttons = buttons.max(max as usize);
                    }
                }
            }
            Some(Reader {
                handle: h,
                pre,
                report_len: caps.InputReportByteLength as usize,
                value_caps: vc,
                buttons,
                skipped: Vec::new(),
            })
        }
    }

    pub fn axes(&self) -> usize {
        self.value_caps.len()
    }

    /// Which axis (0-based) has this HID usage.
    pub fn axis_of(&self, usage: u16) -> Option<usize> {
        self.value_caps.iter().position(|c| unsafe { c.Anonymous.NotRange.Usage } == usage)
    }

    /// Wait for the next input report: (buttons down, 1-based; axis values -1..1). None once the device has gone.
    pub fn read(&mut self) -> Option<(Vec<u16>, Vec<f64>)> {
        let mut buf = vec![0u8; self.report_len.max(1)];
        loop {
            let mut got = 0u32;
            if unsafe { ReadFile(self.handle, buf.as_mut_ptr(), buf.len() as u32, &mut got, std::ptr::null_mut()) } == 0
            {
                return None;
            }
            // a report of another kind (the CarrierAce MFD sends some without its buttons in) says nothing about them
            if let Some(state) = self.parse(&mut buf, got) {
                return Some(state);
            }
            if !self.skipped.contains(&buf[0]) {
                self.skipped.push(buf[0]);
                log::debug!("skipping reports without the buttons in them (report ID {}, {got} bytes)", buf[0]);
            }
        }
    }

    /// The controller's state right now, asked for directly (some devices only report changes).
    pub fn current(&self) -> Option<(Vec<u16>, Vec<f64>)> {
        let mut buf = vec![0u8; self.report_len.max(1)];
        if unsafe { HidD_GetInputReport(self.handle, buf.as_mut_ptr() as _, buf.len() as u32) } == 0 {
            return None;
        }
        let n = buf.len() as u32;
        self.parse(&mut buf, n)
    }

    /// (buttons down, axes), or None for a report that doesn't carry the buttons (another report ID).
    fn parse(&self, buf: &mut [u8], got: u32) -> Option<(Vec<u16>, Vec<f64>)> {
        unsafe {
            let mut usages = vec![0u16; 256];
            let mut n = usages.len() as u32;
            let mut down = Vec::new();
            let status =
                HidP_GetUsages(HidP_Input, 9, 0, usages.as_mut_ptr(), &mut n, self.pre, buf.as_mut_ptr() as _, got);
            if status == HIDP_STATUS_SUCCESS {
                down.extend_from_slice(&usages[..n as usize]);
            } else if self.buttons > 0 {
                return None;
            }
            let mut axes = Vec::new();
            for c in &self.value_caps {
                let mut v = 0u32;
                let usage = c.Anonymous.NotRange.Usage;
                let r =
                    HidP_GetUsageValue(HidP_Input, c.UsagePage, 0, usage, &mut v, self.pre, buf.as_mut_ptr() as _, got);
                if r != HIDP_STATUS_SUCCESS {
                    axes.push(0.0);
                    continue;
                }
                let (lo, hi) = (c.LogicalMin as i64, c.LogicalMax as i64);
                let (lo, hi, v) = if hi <= lo {
                    (0i64, ((1u64 << c.BitSize.min(32)) - 1) as i64, v as i64)
                } else if lo < 0 && c.BitSize > 0 {
                    let bits = c.BitSize.min(32);
                    let sv = if bits < 32 && v & (1 << (bits - 1)) != 0 {
                        v as i64 - (1i64 << bits)
                    } else {
                        v as i32 as i64
                    };
                    (lo, hi, sv)
                } else {
                    (lo, hi, v as i64)
                };
                let span = (hi - lo).max(1) as f64;
                axes.push((((v - lo) as f64 / span) * 2.0 - 1.0).clamp(-1.0, 1.0));
            }
            Some((down, axes))
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        unsafe {
            HidD_FreePreparsedData(self.pre);
            CloseHandle(self.handle);
        }
    }
}

/// Stop a ReadFile that's waiting on another thread.
pub fn cancel(handle: HANDLE) {
    unsafe {
        windows_sys::Win32::System::IO::CancelIoEx(handle, std::ptr::null());
    }
}

/// Whether a report is a WinWing lamp command (SET_LEDX on report 0x02): the only thing these helpers send. The
/// devices take other commands too (some change their firmware or settings), so nothing else may go out through here.
pub fn is_lamp_report(data: &[u8]) -> bool {
    data.len() >= 9 && data[0] == 0x02 && data[5] == 0x03 && data[6] == 0x49
}

fn lamp_only(data: &[u8]) -> bool {
    let ok = is_lamp_report(data);
    if !ok {
        log::error!("refused to send a report that isn't a lamp command");
    }
    ok
}

/// Send an output report to the only device whose path has this vid/pid. False if not exactly one.
pub fn write_to(vid: u16, pid: u16, data: &[u8]) -> bool {
    if !lamp_only(data) {
        return false;
    }
    let tag = format!("vid_{vid:04x}&pid_{pid:04x}");
    let paths: Vec<String> = device_paths().into_iter().filter(|p| p.to_lowercase().contains(&tag)).collect();
    if paths.len() != 1 {
        return false;
    }
    let Some(h) = open(&paths[0], GENERIC_WRITE) else { return false };
    let mut written = 0u32;
    let ok = unsafe { WriteFile(h, data.as_ptr(), data.len() as u32, &mut written, std::ptr::null_mut()) } != 0;
    unsafe { CloseHandle(h) };
    ok && written as usize == data.len()
}

/// Send an output report to the device at this path (one MFD among several).
pub fn write_path(path: &str, data: &[u8]) -> bool {
    if !lamp_only(data) {
        return false;
    }
    let Some(h) = open(path, GENERIC_WRITE) else { return false };
    let mut written = 0u32;
    let ok = unsafe { WriteFile(h, data.as_ptr(), data.len() as u32, &mut written, std::ptr::null_mut()) } != 0;
    unsafe { CloseHandle(h) };
    ok && written as usize == data.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lamp_commands_pass() {
        assert!(is_lamp_report(&crate::lights::report(50)));
        assert!(!is_lamp_report(&[0x02, 0x0d, 0xbe, 0, 0, 0x03, 0x4c, 1, 2, 3]), "the glass command isn't a lamp");
        assert!(!is_lamp_report(&[0xf0, 0, 0, 0, 0, 0x03, 0x49, 1, 2]), "another report");
        assert!(!is_lamp_report(&[0x02, 0x0d, 0xbe, 0, 0, 0x03, 0x49]), "too short");
    }
}
