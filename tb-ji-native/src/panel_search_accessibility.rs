use std::ffi::c_void;

use windows::{
    core::{implement, IUnknown, Interface},
    Win32::{
        Foundation::{
            E_NOTIMPL, HWND as ProviderWindow, LPARAM as ProviderLparam, WPARAM as ProviderWparam,
        },
        System::Variant::VARIANT,
        UI::Accessibility::{
            IRawElementProviderSimple, IRawElementProviderSimple_Impl, ProviderOptions,
            ProviderOptions_ServerSideProvider, UIA_ControlTypePropertyId as CONTROL_TYPE_PROPERTY,
            UIA_EditControlTypeId, UIA_NamePropertyId as NAME_PROPERTY, UiaHostProviderFromHwnd,
            UiaReturnRawElementProvider, UiaRootObjectId, UIA_PATTERN_ID, UIA_PROPERTY_ID,
        },
    },
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, GWLP_USERDATA, WM_GETOBJECT, WM_NCDESTROY,
    },
};

pub(super) const NAME: &str = "搜索动作";

#[implement(IRawElementProviderSimple)]
struct SearchProvider {
    hwnd: isize,
}

#[allow(non_snake_case)]
impl IRawElementProviderSimple_Impl for SearchProvider_Impl {
    fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, _: UIA_PATTERN_ID) -> windows::core::Result<IUnknown> {
        Err(E_NOTIMPL.into())
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
        Ok(match property {
            NAME_PROPERTY => NAME.into(),
            CONTROL_TYPE_PROPERTY => UIA_EditControlTypeId.0.into(),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(ProviderWindow(self.hwnd as HWND)) }
    }
}

pub(super) unsafe fn window_message(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    let window = ProviderWindow(hwnd);
    if message == WM_GETOBJECT && lparam as i32 == UiaRootObjectId {
        // Keep one COM identity per edit HWND, allocated only when queried by UIA.
        let mut provider = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut c_void;
        if provider.is_null() {
            let search: IRawElementProviderSimple = SearchProvider {
                hwnd: hwnd as isize,
            }
            .into();
            provider = search.into_raw();
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, provider as isize);
        }
        let search =
            IRawElementProviderSimple::from_raw_borrowed(&provider).expect("search provider");
        Some(
            UiaReturnRawElementProvider(
                window,
                ProviderWparam(wparam),
                ProviderLparam(lparam),
                search,
            )
            .0,
        )
    } else {
        if message == WM_NCDESTROY {
            let provider = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut c_void;
            if !provider.is_null() {
                UiaReturnRawElementProvider(window, ProviderWparam(0), ProviderLparam(0), None);
                drop(IRawElementProviderSimple::from_raw(provider));
            }
        }
        None
    }
}
