//! Read-only Windows Portable Devices adapter. All COM calls stay on one worker.
use crate::engine::*;
use ::windows::{
    core::{HSTRING, PWSTR},
    Win32::{
        Devices::PortableDevices::*,
        System::{
            Com::{StructuredStorage::PropVariantToFileTime, *},
            Variant::PSTF_UTC,
        },
        UI::Shell::PropertiesSystem::PROPERTYKEY,
    },
};
use anyhow::{ensure, Context, Result};
use std::{collections::HashSet, io::Write};

struct Apartment;
impl Apartment {
    fn new() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
unsafe fn take(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0.cast()));
    s
}
pub fn devices() -> Result<Vec<Device>> {
    let _com = Apartment::new()?;
    unsafe {
        let manager: IPortableDeviceManager =
            CoCreateInstance(&PortableDeviceManager, None, CLSCTX_INPROC_SERVER)?;
        let mut count = 0;
        manager.GetDevices(std::ptr::null_mut(), &mut count)?;
        if count == 0 {
            return Ok(vec![]);
        }
        let mut ids = vec![PWSTR::null(); count as usize];
        manager.GetDevices(ids.as_mut_ptr(), &mut count)?;
        let mut devices = Vec::new();
        for p in ids {
            let id = take(p);
            if !id.to_ascii_lowercase().contains("vid_05ac") {
                continue;
            }
            let mut s = vec![0u16; 512];
            let mut n = s.len() as u32;
            let name = if manager
                .GetDeviceFriendlyName(&HSTRING::from(&id), PWSTR(s.as_mut_ptr()), &mut n)
                .is_ok()
            {
                String::from_utf16_lossy(&s[..s.iter().position(|v| *v == 0).unwrap_or(s.len())])
            } else {
                "iPhone".into()
            };
            devices.push(Device { id, name });
        }
        Ok(devices)
    }
}
pub struct Camera {
    device: IPortableDevice,
    _com: Apartment,
}
pub fn connect(id: &str) -> Result<Camera> {
    let com = Apartment::new()?;
    unsafe {
        let device: IPortableDevice =
            CoCreateInstance(&PortableDeviceFTM, None, CLSCTX_INPROC_SERVER)?;
        let settings: IPortableDeviceValues =
            CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER)?;
        settings.SetUnsignedIntegerValue(&WPD_CLIENT_DESIRED_ACCESS, 0x80000000)?; // GENERIC_READ
        device
            .Open(&HSTRING::from(id), &settings)
            .context("请解锁手机并在 iPhone 上信任这台电脑")?;
        Ok(Camera { device, _com: com })
    }
}
impl Drop for Camera {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.Close();
        }
    }
}
unsafe fn text(v: &IPortableDeviceValues, key: &PROPERTYKEY) -> String {
    v.GetStringValue(key).map(|p| take(p)).unwrap_or_default()
}
unsafe fn date(v: &IPortableDeviceValues, key: &PROPERTYKEY) -> String {
    let Ok(value) = v.GetValue(key) else {
        return String::new();
    };
    let Ok(t) = PropVariantToFileTime(&value, PSTF_UTC) else {
        return String::new();
    };
    let ticks = (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    chrono::DateTime::from_timestamp((ticks / 10000000) as i64 - 11644473600, 0)
        .map(|d| {
            d.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}
impl Source for Camera {
    fn list(&self) -> Result<Vec<Item>> {
        unsafe {
            let content = self.device.Content()?;
            let props = content.Properties()?;
            let mut dirs = vec!["DEVICE".to_string()];
            let mut seen = HashSet::new();
            let mut items = Vec::new();
            while let Some(parent) = dirs.pop() {
                if !seen.insert(parent.clone()) {
                    continue;
                }
                let objects = content.EnumObjects(0, &HSTRING::from(&parent), None)?;
                loop {
                    let mut n = 0;
                    let mut buf = [PWSTR::null(); 32];
                    objects.Next(&mut buf, &mut n).ok()?;
                    if n == 0 {
                        break;
                    }
                    let ids: Vec<String> = buf[..n as usize].iter().map(|p| take(*p)).collect();
                    for id in ids {
                        let v = props.GetValues(&HSTRING::from(&id), None)?;
                        let ty = v.GetGuidValue(&WPD_OBJECT_CONTENT_TYPE)?;
                        if ty == WPD_CONTENT_TYPE_FOLDER || ty == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT
                        {
                            dirs.push(id);
                            continue;
                        }
                        let mut name = text(&v, &WPD_OBJECT_ORIGINAL_FILE_NAME);
                        if name.is_empty() {
                            name = text(&v, &WPD_OBJECT_NAME)
                        }
                        let mut key = text(&v, &WPD_OBJECT_PERSISTENT_UNIQUE_ID);
                        if key.is_empty() {
                            key = format!("{parent}/{id}/{name}")
                        }
                        items.push(Item {
                            key,
                            handle: id,
                            name,
                            size: v
                                .GetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE)
                                .unwrap_or_default(),
                            date: date(&v, &WPD_OBJECT_DATE_CREATED),
                            revision: date(&v, &WPD_OBJECT_DATE_MODIFIED),
                            group: String::new(),
                        });
                    }
                }
            }
            Ok(items)
        }
    }
    fn copy(&self, item: &Item, out: &mut dyn Write) -> Result<()> {
        unsafe {
            let mut opt = None;
            let mut chunk = 0;
            self.device.Content()?.Transfer()?.GetStream(
                &HSTRING::from(&item.handle),
                &WPD_RESOURCE_DEFAULT,
                0,
                &mut chunk,
                &mut opt,
            )?;
            let stream = opt.context("设备未提供可读流")?;
            let mut buf = vec![0u8; chunk.clamp(16384, 1048576) as usize];
            loop {
                let mut n = 0;
                stream
                    .Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut n))
                    .ok()?;
                if n == 0 {
                    break;
                }
                ensure!(n as usize <= buf.len(), "数据流长度异常");
                out.write_all(&buf[..n as usize])?;
            }
        }
        Ok(())
    }
}
