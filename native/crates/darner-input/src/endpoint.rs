//! Which physical device a sound output of Windows is a part of, so that a
//! controller's reports and its sound are known as one pad's. From VODKA
//! (`gameinput/endpoint.rs`, GPL-3.0-or-later).

/// Windows' id of one physical device (`DEVPKEY_Device_ContainerId`): a pad on
/// a cable is a HID device and a sound output of the same one. Two pads of one
/// model differ in it, so an output Windows still lists for a pad that is gone
/// is not taken for that of the pad there now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Container(u128);

impl Container {
    /// `None` for the ids that tell no device from another: null, and the one
    /// of everything that is part of the PC itself
    /// (`{00000000-0000-0000-FFFF-FFFFFFFFFFFF}`).
    pub(crate) fn new(id: u128) -> Option<Container> {
        const THE_PC: u128 = 0xffff_ffff_ffff_ffff;
        (id != 0 && id != THE_PC).then_some(Container(id))
    }
}

/// The physical device that the output `device` is a part of, where Windows
/// says.
///
/// # Safety
/// COM is up on this thread.
pub(crate) unsafe fn container(device: &windows::Win32::Media::Audio::IMMDevice) -> Option<Container> {
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::STGM_READ;
    use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
    use windows::Win32::System::Variant::VT_CLSID;
    /// `PKEY_Device_ContainerId`.
    const CONTAINER_ID: PROPERTYKEY =
        PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c), pid: 2 };
    // SAFETY: COM calls on the endpoint; the property is read as the type it
    // says it is, then freed.
    let id = unsafe {
        let mut value = device.OpenPropertyStore(STGM_READ).ok()?.GetValue(&CONTAINER_ID).ok()?;
        let inner = &value.Anonymous.Anonymous;
        let id = (inner.vt == VT_CLSID && !inner.Anonymous.puuid.is_null()).then(|| (*inner.Anonymous.puuid).to_u128());
        let _ = PropVariantClear(&mut value);
        id
    };
    Container::new(id?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_that_tells_no_device_from_another_is_none() {
        assert_eq!(Container::new(0), None);
        assert_eq!(Container::new(0x00000000_0000_0000_ffff_ffffffffffff), None);
        let pad = 0xec923e11_a71a_11f1_8593_00155d520868;
        assert_eq!(Container::new(pad), Some(Container(pad)));
        assert_ne!(Container::new(pad), Container::new(pad + 1));
    }
}
