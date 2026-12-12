//! Windows' default microphone and speakers: reading which device is the default, and changing it.
//!
//! Loudmouth uses this to become the microphone only while it is open: on start the virtual
//! cable is made the default microphone, and on exit your real one is put back, so apps that
//! follow "Windows default" hear you either way.
//!
//! Reading goes through the documented `IMMDeviceEnumerator`. Changing the default has no
//! documented API; like every audio switcher, this uses the `IPolicyConfig` interface the Sound
//! control panel itself uses. `windows-sys` has no COM interfaces, so the method tables are
//! declared here; only the slots used are typed, the rest are placeholders in order.

/// An audio device as Windows knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Endpoint {
    /// Windows' own id for the device; stays the same across restarts.
    pub id: String,
    /// The name shown in the Sound settings, e.g. "CABLE Output (VB-Audio Virtual Cable)".
    pub name: String,
}

/// Which default a device is: for everything, or for calls ("communications").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Everything,
    Calls,
}

/// Is this recording device the virtual cable's listening end?
pub fn is_cable_output(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("cable output") || (n.contains("vb-audio virtual cable") && !n.contains("16 ch"))
}

/// What to do so Loudmouth is the default microphone: the device to make default (the cable's
/// listening end), and the device to remember as "the real one" to go back to afterwards.
#[derive(Debug, PartialEq, Eq)]
pub struct TakeOver {
    pub cable: Endpoint,
    /// `None` keeps whatever was remembered before.
    pub remember: Option<Endpoint>,
    /// The cable isn't the default yet.
    pub switch: bool,
}

/// Works out how to take over, from the recording devices, the current default, and the
/// microphone Loudmouth itself listens to.
pub fn plan_take_over(mics: &[Endpoint], current: Option<&Endpoint>, own_mic: &str) -> Option<TakeOver> {
    let cable = mics.iter().find(|m| is_cable_output(&m.name))?.clone();
    match current {
        // the usual case: your real microphone is the default, so that's the one to go back to
        Some(now) if now.id != cable.id => Some(TakeOver { cable, remember: Some(now.clone()), switch: true }),
        // the cable is already the default (its installer does that): go back to the microphone
        // Loudmouth listens to
        Some(_) => {
            let own = mics.iter().find(|m| m.name == own_mic && m.id != cable.id).cloned();
            Some(TakeOver { cable, remember: own, switch: false })
        }
        None => Some(TakeOver { cable, remember: None, switch: true }),
    }
}

pub use imp::{default_endpoint, endpoints, set_default};

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;

    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows_sys::core::{GUID, HRESULT};

    use super::{Endpoint, Role};

    const CLSID_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xbcde_0395_e52f_467c_8e3d_c457_9291_692e);
    const IID_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xa956_64d2_9614_4f35_a746_de8d_b636_17e6);
    const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870a_f99c_171d_4f9e_af0d_e63d_f40c_2bc9);
    const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xf867_9f50_850a_41cf_9c72_430f_2902_90c8);
    /// `PKEY_Device_FriendlyName`.
    const NAME_KEY: PropertyKey =
        PropertyKey { fmtid: GUID::from_u128(0xa45c_254e_df1c_4efd_8020_67d1_46a8_50e0), pid: 14 };
    const VT_LPWSTR: u16 = 31;
    const CLSCTX_ALL: u32 = 23;
    const DEVICE_STATE_ACTIVE: u32 = 1;
    /// `eRender` / `eCapture`.
    const RENDER: u32 = 0;
    const CAPTURE: u32 = 1;
    /// `eConsole`, `eMultimedia`, `eCommunications`.
    const ROLES_EVERYTHING: [u32; 2] = [0, 1];
    const ROLE_CALLS: u32 = 2;

    type Slot = usize;
    type This = *mut c_void;

    #[repr(C)]
    struct Unknown {
        query_interface: Slot,
        add_ref: Slot,
        release: unsafe extern "system" fn(This) -> u32,
    }

    #[repr(C)]
    struct DeviceEnumerator {
        base: Unknown,
        enum_audio_endpoints: unsafe extern "system" fn(This, u32, u32, *mut This) -> HRESULT,
        get_default_audio_endpoint: unsafe extern "system" fn(This, u32, u32, *mut This) -> HRESULT,
    }

    #[repr(C)]
    struct DeviceCollection {
        base: Unknown,
        get_count: unsafe extern "system" fn(This, *mut u32) -> HRESULT,
        item: unsafe extern "system" fn(This, u32, *mut This) -> HRESULT,
    }

    #[repr(C)]
    struct Device {
        base: Unknown,
        activate: Slot,
        open_property_store: unsafe extern "system" fn(This, u32, *mut This) -> HRESULT,
        get_id: unsafe extern "system" fn(This, *mut *mut u16) -> HRESULT,
    }

    #[repr(C)]
    struct PropertyStore {
        base: Unknown,
        get_count: Slot,
        get_at: Slot,
        get_value: unsafe extern "system" fn(This, *const PropertyKey, *mut PropVariant) -> HRESULT,
    }

    #[repr(C)]
    struct PolicyConfig {
        base: Unknown,
        get_mix_format: Slot,
        get_device_format: Slot,
        reset_device_format: Slot,
        set_device_format: Slot,
        get_processing_period: Slot,
        set_processing_period: Slot,
        get_share_mode: Slot,
        set_share_mode: Slot,
        get_property_value: Slot,
        set_property_value: Slot,
        set_default_endpoint: unsafe extern "system" fn(This, *const u16, u32) -> HRESULT,
    }

    #[repr(C)]
    struct PropertyKey {
        fmtid: GUID,
        pid: u32,
    }

    /// A `PROPVARIANT` (24 bytes on 64-bit); only the string kind is read.
    #[repr(C)]
    struct PropVariant {
        vt: u16,
        reserved: [u16; 3],
        data: [usize; 2],
    }

    /// A COM interface pointer that is released when dropped.
    struct Com<T>(*mut *const T);

    impl<T> Com<T> {
        fn new(raw: This) -> Option<Self> {
            (!raw.is_null()).then(|| Self(raw.cast()))
        }

        /// # Safety
        /// The pointer must be a live interface whose method table starts like `T`.
        unsafe fn table(&self) -> &T {
            // SAFETY: per the contract above.
            unsafe { &**self.0 }
        }

        fn this(&self) -> This {
            self.0.cast()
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

    /// Runs `work` with COM initialised on this thread.
    fn with_com<R>(work: impl FnOnce() -> R) -> R {
        // SAFETY: balanced with CoUninitialize below when this call did the initialising (or
        // added a reference); a thread already set up differently is left as it is.
        let init = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        let result = work();
        if init >= 0 {
            // SAFETY: as above; every interface `work` obtained has been released by now.
            unsafe { CoUninitialize() };
        }
        result
    }

    /// # Safety
    /// COM must be initialised on this thread, and `iid` must identify an interface whose table
    /// starts like `T`.
    unsafe fn create<T>(clsid: &GUID, iid: &GUID) -> Option<Com<T>> {
        let mut raw: This = std::ptr::null_mut();
        // SAFETY: valid ids and out pointer.
        let hr = unsafe { CoCreateInstance(clsid, std::ptr::null_mut(), CLSCTX_ALL, iid, &raw mut raw) };
        if hr < 0 {
            log::warn!("audio device access failed (0x{hr:08x})");
            return None;
        }
        Com::new(raw)
    }

    /// Takes ownership of a NUL-terminated UTF-16 string from COM's allocator.
    ///
    /// # Safety
    /// `raw` must be null or such a string.
    unsafe fn take_string(raw: *mut u16) -> String {
        if raw.is_null() {
            return String::new();
        }
        // SAFETY: per the contract above; the string is freed once copied.
        unsafe {
            let mut len = 0;
            while *raw.add(len) != 0 {
                len += 1;
            }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(raw, len));
            CoTaskMemFree(raw.cast());
            text
        }
    }

    /// # Safety
    /// `device` must be a live `IMMDevice`.
    unsafe fn describe(device: &Com<Device>) -> Option<Endpoint> {
        // SAFETY: live interface pointers of the matching kinds, and valid out pointers.
        unsafe {
            let mut id: *mut u16 = std::ptr::null_mut();
            if (device.table().get_id)(device.this(), &raw mut id) < 0 {
                return None;
            }
            let id = take_string(id);
            let mut raw: This = std::ptr::null_mut();
            let mut name = String::new();
            if (device.table().open_property_store)(device.this(), 0, &raw mut raw) >= 0
                && let Some(store) = Com::<PropertyStore>::new(raw)
            {
                let mut value = PropVariant { vt: 0, reserved: [0; 3], data: [0; 2] };
                if (store.table().get_value)(store.this(), &NAME_KEY, &raw mut value) >= 0 && value.vt == VT_LPWSTR {
                    name = take_string(value.data[0] as *mut u16);
                }
            }
            Some(Endpoint { id, name })
        }
    }

    fn flow(microphones: bool) -> u32 {
        if microphones { CAPTURE } else { RENDER }
    }

    /// The working microphones (or speakers) Windows has.
    pub fn endpoints(microphones: bool) -> Vec<Endpoint> {
        with_com(|| {
            let mut found = Vec::new();
            // SAFETY: COM is initialised; each pointer is used as the interface it was obtained as.
            unsafe {
                let Some(all) = create::<DeviceEnumerator>(&CLSID_DEVICE_ENUMERATOR, &IID_DEVICE_ENUMERATOR) else {
                    return found;
                };
                let mut raw: This = std::ptr::null_mut();
                if (all.table().enum_audio_endpoints)(all.this(), flow(microphones), DEVICE_STATE_ACTIVE, &raw mut raw)
                    < 0
                {
                    return found;
                }
                let Some(list) = Com::<DeviceCollection>::new(raw) else { return found };
                let mut count = 0u32;
                (list.table().get_count)(list.this(), &raw mut count);
                for i in 0..count {
                    let mut raw: This = std::ptr::null_mut();
                    if (list.table().item)(list.this(), i, &raw mut raw) >= 0
                        && let Some(device) = Com::<Device>::new(raw)
                        && let Some(endpoint) = describe(&device)
                    {
                        found.push(endpoint);
                    }
                }
            }
            found
        })
    }

    /// The default microphone (or speakers) for everything, or for calls.
    pub fn default_endpoint(microphones: bool, role: Role) -> Option<Endpoint> {
        with_com(|| {
            // SAFETY: COM is initialised; each pointer is used as the interface it was obtained as.
            unsafe {
                let all = create::<DeviceEnumerator>(&CLSID_DEVICE_ENUMERATOR, &IID_DEVICE_ENUMERATOR)?;
                let role = if role == Role::Calls { ROLE_CALLS } else { ROLES_EVERYTHING[0] };
                let mut raw: This = std::ptr::null_mut();
                if (all.table().get_default_audio_endpoint)(all.this(), flow(microphones), role, &raw mut raw) < 0 {
                    return None;
                }
                describe(&Com::<Device>::new(raw)?)
            }
        })
    }

    /// Makes the device with this id the default for everything, or for calls. Whether it is a
    /// microphone or speakers follows from the device itself.
    pub fn set_default(id: &str, role: Role) -> bool {
        if id.is_empty() {
            return false;
        }
        let id_w: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
        with_com(|| {
            // SAFETY: COM is initialised; `id_w` is NUL-terminated and outlives the calls.
            unsafe {
                let Some(policy) = create::<PolicyConfig>(&CLSID_POLICY_CONFIG, &IID_POLICY_CONFIG) else {
                    return false;
                };
                let roles: &[u32] = if role == Role::Calls { &[ROLE_CALLS] } else { &ROLES_EVERYTHING };
                roles.iter().all(|&r| {
                    let hr = (policy.table().set_default_endpoint)(policy.this(), id_w.as_ptr(), r);
                    if hr < 0 {
                        log::warn!("changing the default audio device failed (0x{hr:08x})");
                    }
                    hr >= 0
                })
            }
        })
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{Endpoint, Role};

    pub fn endpoints(_microphones: bool) -> Vec<Endpoint> {
        Vec::new()
    }
    pub fn default_endpoint(_microphones: bool, _role: Role) -> Option<Endpoint> {
        None
    }
    pub fn set_default(_id: &str, _role: Role) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mic(id: &str, name: &str) -> Endpoint {
        Endpoint { id: id.into(), name: name.into() }
    }

    fn mics() -> Vec<Endpoint> {
        vec![
            mic("headset", "Microphone (G435 Wireless Gaming Headset)"),
            mic("cable", "CABLE Output (VB-Audio Virtual Cable)"),
            mic("camera", "Microphone (USB 2.0 Camera 2K)"),
        ]
    }

    #[test]
    fn the_cables_listening_end_is_recognised() {
        assert!(is_cable_output("CABLE Output (VB-Audio Virtual Cable)"));
        assert!(!is_cable_output("Microphone (G435 Wireless Gaming Headset)"));
        assert!(!is_cable_output("CABLE Out 16 Ch (VB-Audio Virtual Cable)"));
    }

    #[test]
    fn taking_over_remembers_the_microphone_that_was_the_default() {
        let all = mics();
        let plan = plan_take_over(&all, Some(&all[2]), "Microphone (G435 Wireless Gaming Headset)").unwrap();
        assert_eq!(plan.cable.id, "cable");
        assert_eq!(plan.remember.unwrap().id, "camera", "the default wins over Loudmouth's own choice");
        assert!(plan.switch);
    }

    #[test]
    fn when_the_cable_is_already_the_default_loudmouths_own_microphone_is_the_one_to_go_back_to() {
        let all = mics();
        let plan = plan_take_over(&all, Some(&all[1]), "Microphone (G435 Wireless Gaming Headset)").unwrap();
        assert_eq!(plan.remember.unwrap().id, "headset");
        assert!(!plan.switch);
        let unknown = plan_take_over(&all, Some(&all[1]), "Some unplugged mic").unwrap();
        assert_eq!(unknown.remember, None, "nothing sensible to remember: keep what was remembered before");
    }

    #[test]
    fn without_a_cable_there_is_nothing_to_take_over() {
        let all = vec![mic("headset", "Microphone (G435 Wireless Gaming Headset)")];
        assert_eq!(plan_take_over(&all, Some(&all[0]), "Microphone (G435 Wireless Gaming Headset)"), None);
    }
}
