use std::ffi::c_void;
use windows::{
    Win32::{
        Foundation::PROPERTYKEY,
        Media::Audio::{
            DEVICE_STATE_ACTIVE, ERole, IMMDevice, IMMDeviceEnumerator, eConsole, eMultimedia,
            eRender,
        },
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, STGM_READ},
    },
    core::{BSTR, GUID, HRESULT, HSTRING, IUnknown_Vtbl, Interface, PCWSTR, PWSTR},
};

const FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};
const POLICY_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

// MMDevice enumerates render endpoints but exposes no setter for the system default.
// Windows' PolicyConfig COM interface provides SetDefaultEndpoint after ten methods.
windows_core::imp::define_interface!(
    PolicyConfig,
    PolicyConfigVtable,
    0xf8679f50_850a_41cf_9c72_430f290290c8
);

#[repr(C)]
pub struct PolicyConfigVtable {
    base: IUnknown_Vtbl,
    unused: [usize; 10],
    set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT,
}

#[derive(Default, PartialEq, Eq)]
pub struct Output {
    pub name: Option<String>,
    pub current: Option<String>,
    pub available: bool,
    pub devices: Vec<Device>,
}

#[derive(PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
}

pub fn output(enumerator: &IMMDeviceEnumerator, show_devices: bool) -> Output {
    unsafe {
        let endpoint = enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .ok();
        let current = endpoint.as_ref().and_then(device_id);
        let name = endpoint
            .as_ref()
            .map(|device| device_name(device).unwrap_or_else(fallback_name));
        let collection = enumerator
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .ok();
        let count = collection
            .as_ref()
            .and_then(|items| items.GetCount().ok())
            .unwrap_or(0);
        let mut devices = Vec::new();
        if show_devices && let Some(items) = collection {
            devices.extend((0..count).filter_map(|index| {
                let device = items.Item(index).ok()?;
                Some(Device {
                    id: device_id(&device)?,
                    name: device_name(&device).unwrap_or_else(fallback_name),
                })
            }));
            devices.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        }
        Output {
            name,
            current,
            available: count > 0,
            devices,
        }
    }
}

pub fn select(enumerator: &IMMDeviceEnumerator, id: &str) -> Option<()> {
    unsafe {
        let devices = enumerator
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .ok()?;
        let active = (0..devices.GetCount().ok()?)
            .filter_map(|index| device_id(&devices.Item(index).ok()?))
            .any(|candidate| candidate == id);
        if !active {
            return None;
        }
        let policy: PolicyConfig =
            CoCreateInstance(&POLICY_CLIENT, None, CLSCTX_INPROC_SERVER).ok()?;
        let set = |id: &str, role| {
            let wide = HSTRING::from(id);
            (policy.vtable().set_default_endpoint)(policy.as_raw(), PCWSTR(wide.as_ptr()), role)
                .ok()
        };

        let console = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .ok()
            .and_then(|device| device_id(&device));
        set(id, eConsole).ok()?;
        if set(id, eMultimedia).is_err() {
            if let Some(previous) = console {
                let _ = set(&previous, eConsole);
            }
            return None;
        }
        Some(())
    }
}

fn fallback_name() -> String {
    "Устройство вывода".into()
}

fn device_id(device: &IMMDevice) -> Option<String> {
    unsafe { take_com_string(device.GetId().ok()?) }
}

fn device_name(device: &IMMDevice) -> Option<String> {
    unsafe {
        let properties = device.OpenPropertyStore(STGM_READ).ok()?;
        let value = properties.GetValue(&FRIENDLY_NAME).ok()?;
        let name = BSTR::try_from(&value).ok()?.to_string();
        (!name.is_empty()).then_some(name)
    }
}

unsafe fn take_com_string(value: PWSTR) -> Option<String> {
    if value.is_null() {
        return None;
    }
    unsafe {
        let string = value.to_string().ok();
        CoTaskMemFree(Some(value.0.cast()));
        string
    }
}
