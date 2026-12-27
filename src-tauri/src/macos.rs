use crate::engine::*;
use anyhow::{bail, ensure, Result};
use std::{
    ffi::{c_char, CStr, CString},
    io::Write,
    time::Duration,
};
extern "C" {
    fn pn_list(id: *const c_char, start: i32) -> *mut c_char;
    fn pn_free(ptr: *mut c_char);
    fn pn_read(handle: *const c_char, offset: i64, data: *mut u8, len: i64) -> i64;
}
// These blocking calls must always originate on a background worker.
fn list<T: serde::de::DeserializeOwned>(id: Option<&CString>, start: bool) -> Result<Option<T>> {
    let ptr = unsafe { pn_list(id.map_or(std::ptr::null(), |s| s.as_ptr()), start as i32) };
    ensure!(!ptr.is_null(), "无法读取相机清单");
    let value =
        unsafe { serde_json::from_slice::<serde_json::Value>(CStr::from_ptr(ptr).to_bytes()) };
    unsafe { pn_free(ptr) };
    let v = value?;
    if let Some(error) = v.get("error") {
        bail!("{error}")
    }
    Ok(serde_json::from_value(v)?)
}
pub fn devices() -> Result<Vec<Device>> {
    Ok(list(None, false)?.unwrap_or_default())
}
pub struct Camera(String);
pub fn connect(id: &str) -> Result<Camera> {
    Ok(Camera(id.into()))
}
impl Source for Camera {
    fn list(&self) -> Result<Vec<Item>> {
        let id = CString::new(self.0.as_str())?;
        for n in 0..1200 {
            if let Some(items) = list(Some(&id), n == 0)? {
                return Ok(items);
            }
            std::thread::sleep(Duration::from_millis(250))
        }
        bail!("扫描超时，请解锁手机并重试")
    }
    fn copy(&self, item: &Item, out: &mut dyn Write) -> Result<()> {
        let handle = CString::new(item.handle.as_str())?;
        let mut offset = 0;
        let mut buf = vec![0; 1024 * 1024];
        while offset < item.size {
            let len = (item.size - offset).min(buf.len() as u64);
            let n =
                unsafe { pn_read(handle.as_ptr(), offset as i64, buf.as_mut_ptr(), len as i64) };
            ensure!(n > 0 && n <= len as i64, "读取失败，请检查 USB 连接与授权");
            out.write_all(&buf[..n as usize])?;
            offset += n as u64;
        }
        Ok(())
    }
}
