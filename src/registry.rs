//! Keys of the registry that count for the whole PC.

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_MULTI_SZ, REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS,
    REG_SZ, REG_VALUE_TYPE, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegEnumKeyExW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW,
};
use windows::core::{HSTRING, Owned, PCWSTR, PWSTR, Result};

pub struct Key(Owned<HKEY>);

/// A value as it is stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Value {
    kind: u32,
    data: Vec<u8>,
}

impl Value {
    fn new(kind: REG_VALUE_TYPE, data: Vec<u8>) -> Self {
        Self { kind: kind.0, data }
    }

    pub fn number(number: u32) -> Self {
        Self::new(REG_DWORD, number.to_le_bytes().into())
    }

    pub fn text(text: &str) -> Self {
        Self::new(REG_SZ, text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect())
    }

    pub fn list<T: AsRef<str>>(texts: &[T]) -> Self {
        let texts = texts.iter().flat_map(|text| text.as_ref().encode_utf16().chain([0]));
        Self::new(REG_MULTI_SZ, texts.chain([0]).flat_map(u16::to_le_bytes).collect())
    }

    pub fn as_number(&self) -> Option<u32> {
        let data = self.data.first_chunk().filter(|_| self.kind == REG_DWORD.0)?;
        Some(u32::from_le_bytes(*data))
    }

    /// The text, or all texts of a list.
    pub fn as_texts(&self) -> Vec<String> {
        if self.kind != REG_SZ.0 && self.kind != REG_MULTI_SZ.0 {
            return Vec::new();
        }
        let letters: Vec<u16> = self.data.as_chunks().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        letters.split(|letter| *letter == 0).filter(|text| !text.is_empty()).map(String::from_utf16_lossy).collect()
    }
}

impl Key {
    /// Opens a key to read it, if there is one.
    pub fn open(path: &str) -> Option<Self> {
        Self::open_with(path, KEY_READ).ok()
    }

    pub fn open_for_change(path: &str) -> Result<Self> {
        Self::open_with(path, KEY_READ | KEY_SET_VALUE)
    }

    fn open_with(path: &str, rights: REG_SAM_FLAGS) -> Result<Self> {
        let mut key = HKEY::default();
        unsafe {
            RegOpenKeyExW(HKEY_LOCAL_MACHINE, &HSTRING::from(path), None, rights, &mut key).ok()?;
            Ok(Self(Owned::new(key)))
        }
    }

    /// Opens a key, and makes it if there is none.
    pub fn create(path: &str) -> Result<Self> {
        let (mut key, rights) = (HKEY::default(), KEY_READ | KEY_SET_VALUE);
        unsafe {
            let path = &HSTRING::from(path);
            RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                path,
                None,
                None,
                REG_OPTION_NON_VOLATILE,
                rights,
                None,
                &mut key,
                None,
            )
            .ok()?;
            Ok(Self(Owned::new(key)))
        }
    }

    /// Removes a key with everything in it.
    pub fn delete(path: &str) -> Result<()> {
        match unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, &HSTRING::from(path)) } {
            ERROR_FILE_NOT_FOUND => Ok(()),
            result => result.ok(),
        }
    }

    /// Reads a value. The one without a name has an empty one.
    pub fn get(&self, name: &str) -> Option<Value> {
        let (name, mut kind, mut size) = (HSTRING::from(name), REG_VALUE_TYPE::default(), 0);
        unsafe {
            RegQueryValueExW(*self.0, &name, None, Some(&mut kind), None, Some(&mut size)).ok().ok()?;
            let mut data = vec![0; size as usize];
            let place = Some(data.as_mut_ptr());
            RegQueryValueExW(*self.0, &name, None, Some(&mut kind), place, Some(&mut size)).ok().ok()?;
            data.truncate(size as usize);
            Some(Value::new(kind, data))
        }
    }

    pub fn set(&self, name: &str, value: &Value) -> Result<()> {
        let kind = REG_VALUE_TYPE(value.kind);
        unsafe { RegSetValueExW(*self.0, &HSTRING::from(name), None, kind, Some(&value.data)) }.ok()
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        match unsafe { RegDeleteValueW(*self.0, &HSTRING::from(name)) } {
            ERROR_FILE_NOT_FOUND => Ok(()),
            result => result.ok(),
        }
    }

    /// The names of the keys in this one.
    pub fn keys(&self) -> Vec<String> {
        let mut names = Vec::new();
        // The longest name that a key can have, and a zero.
        let mut name = [0; 256];
        loop {
            let mut length = name.len() as u32;
            let place = Some(PWSTR(name.as_mut_ptr()));
            let index = names.len() as u32;
            let found = unsafe { RegEnumKeyExW(*self.0, index, place, &mut length, None, None, None, None) };
            if found != ERROR_SUCCESS {
                return names;
            }
            names.push(unsafe { PCWSTR(name.as_ptr()).to_string() }.unwrap_or_default());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_stored_as_windows_does_it() {
        assert_eq!(Value::number(7).as_number(), Some(7));
        assert_eq!(Value::text("7").as_number(), None);
        assert_eq!(Value::text("Größe").as_texts(), ["Größe"]);
        let list = Value::list(&["{a}", "{b}"]);
        assert_eq!(list.as_texts(), ["{a}", "{b}"]);
        assert_eq!(list.data.len(), 2 * ("{a}{b}".len() + 3));
        assert!(Value::list::<&str>(&[]).as_texts().is_empty());
        // Every Windows has this one.
        let windows = Key::open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").unwrap();
        assert!(!windows.get("SystemRoot").unwrap().as_texts().is_empty());
        assert!(windows.keys().iter().any(|key| key == "Winlogon"));
        assert!(windows.get("no such value").is_none() && Key::open("no such key").is_none());
    }
}
