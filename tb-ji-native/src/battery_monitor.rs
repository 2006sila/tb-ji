use std::io;
use windows_sys::Win32::{
    Foundation::HWND,
    System::{
        Power::{
            GetSystemPowerStatus, RegisterPowerSettingNotification,
            UnregisterPowerSettingNotification, HPOWERNOTIFY, SYSTEM_POWER_STATUS,
        },
        SystemServices::{GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING},
    },
    UI::WindowsAndMessaging::DEVICE_NOTIFY_WINDOW_HANDLE,
};

pub(super) struct Notifications([HPOWERNOTIFY; 2]);

pub(super) fn subscribe(hwnd: HWND) -> Notifications {
    Notifications(
        [GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING].map(|guid| {
            let handle = unsafe {
                RegisterPowerSettingNotification(hwnd, &guid, DEVICE_NOTIFY_WINDOW_HANDLE)
            };
            if handle == 0 {
                eprintln!("注册电源通知失败：{}", io::Error::last_os_error());
            }
            handle
        }),
    )
}

impl Drop for Notifications {
    fn drop(&mut self) {
        for handle in self.0 {
            if handle != 0 && unsafe { UnregisterPowerSettingNotification(handle) } == 0 {
                eprintln!("注销电源通知失败：{}", io::Error::last_os_error());
            }
        }
    }
}

fn reading(status: SYSTEM_POWER_STATUS) -> Option<(bool, u8)> {
    // BatteryFlag bit 7 means no battery. Windows reports unknown values as 255.
    (status.BatteryFlag & 128 == 0 && status.ACLineStatus <= 1 && status.BatteryLifePercent <= 100)
        .then_some((status.ACLineStatus == 1, status.BatteryLifePercent))
}

pub(super) fn read() -> Option<(bool, u8)> {
    let mut status = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        eprintln!("读取电源状态失败：{}", io::Error::last_os_error());
        return None;
    }
    reading(status)
}

#[test]
fn missing_battery_and_unknown_readings_do_not_mimic_charging() {
    let sample = |ac, flag, percent| {
        reading(SYSTEM_POWER_STATUS {
            ACLineStatus: ac,
            BatteryFlag: flag,
            BatteryLifePercent: percent,
            ..Default::default()
        })
    };
    assert_eq!(sample(1, 128, 100), None);
    assert_eq!(sample(1, 255, 100), None);
    assert_eq!(sample(255, 1, 80), None);
    assert_eq!(sample(0, 1, 255), None);
    assert_eq!(sample(0, 4, 0), Some((false, 0)));
    assert_eq!(sample(1, 1, 80), Some((true, 80)));
}
