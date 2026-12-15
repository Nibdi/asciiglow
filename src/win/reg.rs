//! Text values under HKEY_CURRENT_USER, read and written with the Windows API.
//! `reg.exe` prints in the console's code page, which breaks paths with letters
//! like the one in "C:\Users\Åsa".

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn error(what: &str, name: &str, code: u32) -> String {
    format!("could not {what} {name}: {}", std::io::Error::from_raw_os_error(code as i32))
}

/// The value's text, or None when the key or value does not exist.
pub fn get(key: &str, name: &str) -> Result<Option<String>, String> {
    let (k, n) = (wide(key), wide(name));
    let mut buf = vec![0u16; 512];
    loop {
        let mut bytes = (buf.len() * 2) as u32;
        // SAFETY: the strings end in 0, and `bytes` is the size of `buf`.
        let code = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                k.as_ptr(),
                n.as_ptr(),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        match code {
            ERROR_SUCCESS => {
                let text = &buf[..(bytes as usize / 2).min(buf.len())];
                let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
                return Ok(Some(String::from_utf16_lossy(&text[..end])));
            }
            ERROR_MORE_DATA => buf.resize((bytes as usize / 2 + 1).max(buf.len() * 2), 0),
            ERROR_FILE_NOT_FOUND => return Ok(None),
            _ => return Err(error("read", name, code)),
        }
    }
}

/// Sets a REG_SZ value. Creates the key when it is missing.
pub fn set(key: &str, name: &str, data: &str) -> Result<(), String> {
    let (k, n, d) = (wide(key), wide(name), wide(data));
    // SAFETY: the strings end in 0, and the size is that of `d` in bytes.
    let code = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), REG_SZ, d.as_ptr().cast(), (d.len() * 2) as u32) };
    if code == ERROR_SUCCESS { Ok(()) } else { Err(error("set", name, code)) }
}

/// Deletes a value; one that is not there is fine.
pub fn delete(key: &str, name: &str) -> Result<(), String> {
    let (k, n) = (wide(key), wide(name));
    // SAFETY: both strings end in 0.
    let code = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr()) };
    if code == ERROR_SUCCESS || code == ERROR_FILE_NOT_FOUND { Ok(()) } else { Err(error("delete", name, code)) }
}
