//! Windows-specific helpers. Other platforms get harmless fallbacks so the app (and its tests)
//! still build there.

use std::path::Path;

pub use imp::*;

/// Opens a folder in the file manager.
pub fn open_folder(dir: &Path) {
    #[cfg(windows)]
    let result = std::process::Command::new("explorer").arg(dir).spawn();
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(dir).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let result = std::process::Command::new("xdg-open").arg(dir).spawn();
    if let Err(e) = result {
        log::warn!("opening {}: {e}", dir.display());
    }
}

/// Opens a web page in the default browser.
pub fn open_url(url: &str) {
    #[cfg(windows)]
    let result = std::process::Command::new("explorer").arg(url).spawn();
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let result = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(e) = result {
        log::warn!("opening {url}: {e}");
    }
}

/// Opens Windows' list of recording devices, where the default microphone is chosen.
pub fn open_recording_devices() {
    #[cfg(windows)]
    if let Err(e) = std::process::Command::new("control").arg("mmsys.cpl,,1").spawn() {
        log::warn!("opening the sound settings: {e}");
    }
}

/// Shows a file selected in Explorer.
pub fn show_in_folder(file: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if let Err(e) =
            std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", file.display())).spawn()
        {
            log::warn!("showing {}: {e}", file.display());
        }
    }
    #[cfg(not(windows))]
    if let Some(dir) = file.parent() {
        open_folder(dir);
    }
}

#[cfg(windows)]
mod imp {
    use std::ffi::{OsStr, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};

    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND};
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
        RegQueryValueExW, RegSetValueExW,
    };
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyNameTextW, MapVirtualKeyW};
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOLDERID_Programs, SHFILEOPSTRUCTW,
        SHFileOperationW, SHGetKnownFolderPath, SetCurrentProcessExplicitAppUserModelID,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SW_RESTORE, SetForegroundWindow, ShowWindow};
    use windows_sys::core::PWSTR;

    use crate::keys::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const APP_NAME: &str = "Loudmouth";
    /// The taskbar identity; the Start menu shortcut carries the same one so pins match the window.
    const APP_ID: &str = "Loudmouth.Soundboard";

    fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
        s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
    }

    /// Puts (or keeps) a "Loudmouth" shortcut in the Start menu, so Windows search finds the app.
    /// Returns whether the shortcut had to be written. Leaves an up-to-date shortcut alone.
    pub fn add_to_start_menu() -> std::io::Result<bool> {
        let exe = std::env::current_exe()?;
        let dir = start_menu_programs()?;
        std::fs::create_dir_all(&dir)?;
        let link = dir.join("Loudmouth.lnk");
        // SAFETY: COM is initialised for this thread here and uninitialised after `shell_link`
        // has released every interface it obtained.
        unsafe {
            let init = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
            let result = shortcut::write(&link, &exe, APP_ID);
            if init >= 0 {
                CoUninitialize();
            }
            result
        }
    }

    /// The current user's Start menu "Programs" folder.
    fn start_menu_programs() -> std::io::Result<PathBuf> {
        let mut raw: PWSTR = std::ptr::null_mut();
        // SAFETY: valid folder id and out pointer; the returned string is freed below.
        let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_Programs, 0, std::ptr::null_mut(), &raw mut raw) };
        if hr < 0 || raw.is_null() {
            return Err(std::io::Error::other(format!("no Start menu folder (0x{hr:08x})")));
        }
        // SAFETY: `raw` is a NUL-terminated UTF-16 string owned by COM's allocator.
        let path = unsafe {
            let len = (0..).take_while(|&i| *raw.add(i) != 0).count();
            let path = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(raw, len)));
            CoTaskMemFree(raw.cast());
            path
        };
        Ok(path)
    }

    /// Returns false if another copy is already running, after bringing its window forward.
    pub fn claim_single_instance() -> bool {
        let name = wide("Local\\LoudmouthSoundboard");
        // SAFETY: `name` is a valid NUL-terminated UTF-16 string that outlives the call. The mutex
        // handle is deliberately kept open for the life of the process.
        let already = unsafe {
            CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            GetLastError() == ERROR_ALREADY_EXISTS
        };
        if already {
            let title = wide(APP_NAME);
            // SAFETY: valid NUL-terminated title; a null class name means "any class".
            unsafe {
                let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
                if !hwnd.is_null() {
                    ShowWindow(hwnd, SW_RESTORE);
                    SetForegroundWindow(hwnd);
                }
            }
        }
        !already
    }

    /// Gives the app its own taskbar identity.
    pub fn set_app_id() {
        let id = wide(APP_ID);
        // SAFETY: valid NUL-terminated UTF-16 string.
        unsafe {
            SetCurrentProcessExplicitAppUserModelID(id.as_ptr());
        }
    }

    /// Screen pixels per logical point, before any window exists.
    pub fn system_scale() -> f32 {
        // SAFETY: no arguments; returns 96 when the process isn't DPI aware.
        let dpi = unsafe { GetDpiForSystem() };
        if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
    }

    /// A dark title bar that matches the app (Windows 10 20H1+ and Windows 11).
    pub fn style_title_bar(hwnd: isize, background: [u8; 3]) {
        let hwnd = hwnd as HWND;
        let on: i32 = 1;
        let color: u32 = u32::from(background[0]) | (u32::from(background[1]) << 8) | (u32::from(background[2]) << 16);
        // SAFETY: `hwnd` is our live window; the attribute values point to locals of the stated size.
        unsafe {
            DwmSetWindowAttribute(hwnd, 20, (&raw const on).cast(), 4); // DWMWA_USE_IMMERSIVE_DARK_MODE
            DwmSetWindowAttribute(hwnd, 35, (&raw const color).cast(), 4); // DWMWA_CAPTION_COLOR
        }
    }

    pub fn system_key_name(vk: u32) -> Option<String> {
        let mut buf = [0u16; 32];
        // SAFETY: plain value arguments; the buffer length passed matches the buffer.
        let len = unsafe {
            let scan = MapVirtualKeyW(vk, 0);
            if scan == 0 {
                return None;
            }
            GetKeyNameTextW((scan << 16) as i32, buf.as_mut_ptr(), buf.len() as i32)
        };
        (len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }

    fn down(vk: i32) -> bool {
        // SAFETY: plain value argument.
        (unsafe { GetAsyncKeyState(vk) } as u16) & 0x8000 != 0
    }

    /// The modifier keys held right now, as hotkey flags.
    pub fn current_modifiers() -> u32 {
        (if down(0x11) { MOD_CONTROL } else { 0 })
            | (if down(0x12) { MOD_ALT } else { 0 })
            | (if down(0x10) { MOD_SHIFT } else { 0 })
            | (if down(0x5B) || down(0x5C) { MOD_WIN } else { 0 })
    }

    /// Every non-modifier key held right now. The hotkey dialog uses this so it can tell the
    /// number pad from the top-row digits, which egui can't.
    pub fn keys_down() -> Vec<u32> {
        (0x08..0xFF)
            .filter(|&vk| !crate::keys::is_modifier(vk) && !(0x01..=0x06).contains(&vk) && down(vk as i32))
            .collect()
    }

    pub const READS_KEYBOARD: bool = true;

    /// Moves a file to the Recycle Bin.
    pub fn send_to_recycle_bin(path: &Path) -> bool {
        let mut from: Vec<u16> = path.as_os_str().encode_wide().collect();
        from.extend([0, 0]); // the list of paths ends with an empty one
        let mut op = SHFILEOPSTRUCTW {
            hwnd: std::ptr::null_mut(),
            wFunc: FO_DELETE,
            pFrom: from.as_ptr(),
            pTo: std::ptr::null(),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI) as u16,
            fAnyOperationsAborted: 0,
            hNameMappings: std::ptr::null_mut(),
            lpszProgressTitle: std::ptr::null(),
        };
        // SAFETY: `op` is fully initialised and `from` is double-NUL-terminated and outlives the call.
        unsafe { SHFileOperationW(&raw mut op) == 0 && op.fAnyOperationsAborted == 0 }
    }

    fn open_run_key(access: u32) -> Option<HKEY> {
        let key = wide(RUN_KEY);
        let mut hkey: HKEY = std::ptr::null_mut();
        // SAFETY: valid NUL-terminated key path and a valid out pointer.
        let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, access, &raw mut hkey) };
        (rc == 0).then_some(hkey)
    }

    pub fn autostart_enabled() -> bool {
        let Some(hkey) = open_run_key(KEY_QUERY_VALUE) else { return false };
        let name = wide(APP_NAME);
        // SAFETY: `hkey` was opened above; null data pointers ask only whether the value exists.
        unsafe {
            let rc = RegQueryValueExW(
                hkey,
                name.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            RegCloseKey(hkey);
            rc == 0
        }
    }

    /// Adds or removes Loudmouth from the programs Windows starts at sign-in.
    pub fn set_autostart(on: bool) -> std::io::Result<()> {
        let hkey = open_run_key(KEY_SET_VALUE).ok_or_else(|| std::io::Error::other("can't open the startup list"))?;
        let name = wide(APP_NAME);
        // SAFETY: `hkey` is open; the value is a NUL-terminated UTF-16 string whose byte length is passed.
        let rc = unsafe {
            let rc = if on {
                let exe = std::env::current_exe()?;
                let value = wide(format!("\"{}\" --minimized", exe.display()));
                RegSetValueExW(hkey, name.as_ptr(), 0, REG_SZ, value.as_ptr().cast(), (value.len() * 2) as u32)
            } else {
                let rc = RegDeleteValueW(hkey, name.as_ptr());
                if rc == 2 { 0 } else { rc } // already gone is fine
            };
            RegCloseKey(hkey);
            rc
        };
        if rc == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(rc as i32)) }
    }

    /// If Loudmouth starts with Windows, makes sure it's this program that starts (the entry may
    /// still point at the old Python version, or at a folder the program was moved from).
    pub fn refresh_autostart() {
        if autostart_enabled()
            && let Err(e) = set_autostart(true)
        {
            log::warn!("updating the startup entry: {e}");
        }
    }

    /// Writes `.lnk` files through the Shell's own `IShellLinkW`, `IPersistFile` and
    /// `IPropertyStore` COM objects. `windows-sys` has no COM interfaces, so their method tables
    /// are declared here; only the slots used are typed, the rest are placeholders in order.
    mod shortcut {
        use std::ffi::c_void;
        use std::os::windows::ffi::OsStrExt;
        use std::path::Path;

        use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
        use windows_sys::core::{GUID, HRESULT};

        const CLSID_SHELL_LINK: GUID = GUID::from_u128(0x0002_1401_0000_0000_c000_0000_0000_0046);
        const IID_SHELL_LINK_W: GUID = GUID::from_u128(0x0002_14f9_0000_0000_c000_0000_0000_0046);
        const IID_PERSIST_FILE: GUID = GUID::from_u128(0x0000_010b_0000_0000_c000_0000_0000_0046);
        const IID_PROPERTY_STORE: GUID = GUID::from_u128(0x886d_8eeb_8cf2_4446_8d02_cdba_1dbd_cf99);
        /// `PKEY_AppUserModel_ID`.
        const APP_ID_KEY: PropertyKey =
            PropertyKey { fmtid: GUID::from_u128(0x9f4c_2855_9f79_4b39_a8d0_e1d4_2de1_d5f3), pid: 5 };
        const VT_LPWSTR: u16 = 31;
        const MAX_PATH: usize = 260;

        type Slot = usize;

        #[repr(C)]
        struct Unknown {
            query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
            add_ref: Slot,
            release: unsafe extern "system" fn(*mut c_void) -> u32,
        }

        #[repr(C)]
        struct ShellLinkW {
            base: Unknown,
            get_path: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut c_void, u32) -> HRESULT,
            get_id_list: Slot,
            set_id_list: Slot,
            get_description: Slot,
            set_description: unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT,
            get_working_directory: Slot,
            set_working_directory: unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT,
            get_arguments: Slot,
            set_arguments: Slot,
            get_hotkey: Slot,
            set_hotkey: Slot,
            get_show_cmd: Slot,
            set_show_cmd: Slot,
            get_icon_location: Slot,
            set_icon_location: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> HRESULT,
            set_relative_path: Slot,
            resolve: Slot,
            set_path: unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT,
        }

        #[repr(C)]
        struct PersistFile {
            base: Unknown,
            get_class_id: Slot,
            is_dirty: Slot,
            load: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> HRESULT,
            save: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> HRESULT,
            save_completed: Slot,
            get_cur_file: Slot,
        }

        #[repr(C)]
        struct PropertyStore {
            base: Unknown,
            get_count: Slot,
            get_at: Slot,
            get_value: Slot,
            set_value: unsafe extern "system" fn(*mut c_void, *const PropertyKey, *const PropVariant) -> HRESULT,
            commit: unsafe extern "system" fn(*mut c_void) -> HRESULT,
        }

        #[repr(C)]
        struct PropertyKey {
            fmtid: GUID,
            pid: u32,
        }

        /// The start of a `PROPVARIANT` holding a string pointer (24 bytes on 64-bit, like the real one).
        #[repr(C)]
        struct PropVariant {
            vt: u16,
            reserved: [u16; 3],
            data: [usize; 2],
        }

        /// A COM interface pointer that is released when dropped.
        struct Com<T>(*mut *const T);

        impl<T> Com<T> {
            /// # Safety
            /// `self` must hold a live interface pointer whose table starts like `T`.
            unsafe fn table(&self) -> &T {
                // SAFETY: per the contract above.
                unsafe { &**self.0 }
            }

            fn this(&self) -> *mut c_void {
                self.0.cast()
            }

            /// # Safety
            /// `iid` must identify an interface whose method table starts like `U`.
            unsafe fn query<U>(&self, iid: &GUID) -> Option<Com<U>> {
                let mut out: *mut c_void = std::ptr::null_mut();
                // SAFETY: every COM table starts with IUnknown; `out` is a valid out pointer.
                let hr = unsafe {
                    ((*self.0.cast::<*const Unknown>()).as_ref()?.query_interface)(self.this(), iid, &raw mut out)
                };
                (hr >= 0 && !out.is_null()).then(|| Com(out.cast()))
            }
        }

        impl<T> Drop for Com<T> {
            fn drop(&mut self) {
                // SAFETY: the pointer is live (we hold a reference) and every table starts with IUnknown.
                unsafe {
                    if let Some(unknown) = (*self.0.cast::<*const Unknown>()).as_ref() {
                        (unknown.release)(self.this());
                    }
                }
            }
        }

        fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
            s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
        }

        fn check(hr: HRESULT, what: &str) -> std::io::Result<()> {
            if hr >= 0 { Ok(()) } else { Err(std::io::Error::other(format!("{what} failed (0x{hr:08x})"))) }
        }

        /// Creates or updates the shortcut at `link` so it starts `exe`. Returns false if it
        /// already did.
        ///
        /// # Safety
        /// COM must be initialised on this thread.
        pub unsafe fn write(link: &Path, exe: &Path, app_id: &str) -> std::io::Result<bool> {
            let mut raw: *mut c_void = std::ptr::null_mut();
            // SAFETY: valid class and interface ids and out pointer.
            let hr = unsafe {
                CoCreateInstance(
                    &CLSID_SHELL_LINK,
                    std::ptr::null_mut(),
                    CLSCTX_INPROC_SERVER,
                    &IID_SHELL_LINK_W,
                    &raw mut raw,
                )
            };
            check(hr, "creating a shortcut")?;
            let shell_link: Com<ShellLinkW> = Com(raw.cast());
            // SAFETY (all blocks below): the pointers come from CoCreateInstance / QueryInterface
            // for the matching interface ids, and every string passed is NUL-terminated UTF-16
            // that outlives the call.
            let file: Com<PersistFile> = unsafe { shell_link.query(&IID_PERSIST_FILE) }
                .ok_or_else(|| std::io::Error::other("shortcut can't be saved"))?;
            let link_w = wide(link);
            if link.exists() {
                let mut buf = [0u16; MAX_PATH * 4];
                let current = unsafe {
                    ((file.table().load)(file.this(), link_w.as_ptr(), 0) >= 0
                        && (shell_link.table().get_path)(
                            shell_link.this(),
                            buf.as_mut_ptr(),
                            buf.len() as i32,
                            std::ptr::null_mut(),
                            0,
                        ) >= 0)
                        .then(|| String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]))
                };
                if current.is_some_and(|c| c.eq_ignore_ascii_case(&exe.to_string_lossy())) {
                    return Ok(false);
                }
            }
            let exe_w = wide(exe);
            let dir_w = wide(exe.parent().unwrap_or(exe));
            let description = wide("Soundboard and voice changer for games and calls");
            unsafe {
                let t = shell_link.table();
                check((t.set_path)(shell_link.this(), exe_w.as_ptr()), "setting the shortcut's program")?;
                check((t.set_working_directory)(shell_link.this(), dir_w.as_ptr()), "setting the shortcut's folder")?;
                check((t.set_icon_location)(shell_link.this(), exe_w.as_ptr(), 0), "setting the shortcut's icon")?;
                check(
                    (t.set_description)(shell_link.this(), description.as_ptr()),
                    "setting the shortcut's description",
                )?;
                // the same identity as the window, so a pinned shortcut and the running app share one taskbar button
                if let Some(store) = shell_link.query::<PropertyStore>(&IID_PROPERTY_STORE) {
                    let id = wide(app_id);
                    let value = PropVariant { vt: VT_LPWSTR, reserved: [0; 3], data: [id.as_ptr() as usize, 0] };
                    let s = store.table();
                    if (s.set_value)(store.this(), &APP_ID_KEY, &value) >= 0 {
                        (s.commit)(store.this());
                    }
                }
                check((file.table().save)(file.this(), link_w.as_ptr(), 1), "saving the shortcut")?;
            }
            Ok(true)
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;

    pub fn claim_single_instance() -> bool {
        true
    }
    pub fn set_app_id() {}
    pub fn system_scale() -> f32 {
        1.0
    }
    pub fn style_title_bar(_hwnd: isize, _background: [u8; 3]) {}
    pub fn system_key_name(_vk: u32) -> Option<String> {
        None
    }
    pub fn current_modifiers() -> u32 {
        0
    }
    pub fn keys_down() -> Vec<u32> {
        Vec::new()
    }
    pub const READS_KEYBOARD: bool = false;
    pub fn send_to_recycle_bin(path: &Path) -> bool {
        std::fs::remove_file(path).is_ok()
    }
    pub fn autostart_enabled() -> bool {
        false
    }
    pub fn set_autostart(_on: bool) -> std::io::Result<()> {
        Err(std::io::Error::other("only available on Windows"))
    }
    pub fn refresh_autostart() {}
    #[expect(clippy::unnecessary_wraps, reason = "same signature as the Windows version")]
    pub fn add_to_start_menu() -> std::io::Result<bool> {
        Ok(false)
    }
}
