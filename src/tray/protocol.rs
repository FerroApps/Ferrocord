//! "Open `discord://` links with Ferrocord": a per-user registration under
//! `HKCU\Software\Classes\discord` (Windows only), made only when the user
//! turns the setting on. What was registered before is kept under
//! `HKCU\Software\Ferrocord` and put back when it is turned off.

/// Whether the platform supports the setting.
pub const SUPPORTED: bool = cfg!(windows);

/// The command Windows runs for a link. The link comes last, after
/// `--url`, and the app reads nothing past it.
pub fn command_for(exe: &str) -> String {
    format!("\"{exe}\" --url \"%1\"")
}

/// Whether a registered command is one of ours (also from an older folder).
pub fn is_ours(command: &str) -> bool {
    command.ends_with(" --url \"%1\"") && command.to_ascii_lowercase().contains("ferrocord")
}

/// How to take the registration back.
#[derive(Debug, PartialEq, Eq)]
pub enum Undo {
    /// Another program holds it now: leave it alone.
    Leave,
    /// Put the previous command back.
    Restore(String),
    /// The whole key was ours.
    RemoveKey,
    /// The key was there without a command.
    RemoveCommand,
}

pub fn undo(current: Option<&str>, previous: Option<&str>, created_key: bool) -> Undo {
    if !current.is_some_and(is_ours) {
        return Undo::Leave;
    }
    match previous.filter(|p| !p.is_empty()) {
        Some(p) => Undo::Restore(p.to_owned()),
        None if created_key => Undo::RemoveKey,
        None => Undo::RemoveCommand,
    }
}

#[cfg(windows)]
pub use registry::{current, set_enabled};

/// There is nothing to register elsewhere.
#[cfg(not(windows))]
pub fn current() -> bool {
    false
}

#[cfg(not(windows))]
pub fn set_enabled(_on: bool) -> Result<bool, String> {
    Err(crate::i18n::tr("Registering the link handler is only supported on Windows").into())
}

#[cfg(windows)]
mod registry {
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, REG_SZ, RRF_RT_REG_SZ, RegCloseKey, RegDeleteKeyValueW,
        RegDeleteTreeW, RegGetValueW, RegOpenKeyExW, RegSetKeyValueW,
    };

    use super::{Undo, command_for, is_ours, undo};
    use crate::i18n::{tr, trf};

    const ROOT: &str = r"Software\Classes\discord";
    const COMMAND: &str = r"Software\Classes\discord\shell\open\command";
    const BACKUP: &str = r"Software\Ferrocord\DiscordProtocol";
    const PREVIOUS: &str = "PreviousCommand";
    const CREATED: &str = "CreatedKey";
    /// The unnamed value of a key.
    const DEFAULT: &str = "";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn check(status: u32) -> Result<(), String> {
        if status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        Err(trf(
            tr("Windows refused the change (error {code})"),
            &[("code", &status as &dyn std::fmt::Display)],
        ))
    }

    /// A string value; `None` when the key or value is not there.
    fn read(key: &str, name: &str) -> Result<Option<String>, String> {
        let (key, name) = (wide(key), wide(name));
        let mut bytes = 0u32;
        // SAFETY: NUL-terminated strings; a null buffer asks for the size.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut bytes,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check(status)?;
        let mut data = vec![0u16; (bytes as usize).div_ceil(2)];
        // SAFETY: `data` holds at least `bytes` bytes.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                data.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        check(status)?;
        let end = data.iter().position(|c| *c == 0).unwrap_or(data.len());
        Ok(Some(String::from_utf16_lossy(&data[..end])))
    }

    /// Sets a string value, creating the key.
    fn write(key: &str, name: &str, value: &str) -> Result<(), String> {
        let (key, name, data) = (wide(key), wide(name), wide(value));
        let bytes = u32::try_from(data.len() * 2).map_err(|e| e.to_string())?;
        // SAFETY: NUL-terminated strings; `data` is a REG_SZ whose byte
        // length includes the terminator.
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                data.as_ptr().cast(),
                bytes,
            )
        };
        check(status)
    }

    fn key_exists(path: &str) -> bool {
        let path = wide(path);
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: NUL-terminated path and a valid out-pointer; an opened
        // key is closed at once.
        unsafe {
            let status = RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut key);
            if status == ERROR_SUCCESS {
                RegCloseKey(key);
            }
            status == ERROR_SUCCESS
        }
    }

    /// Deletes a key with everything under it; absent is fine.
    fn delete_key(path: &str) -> Result<(), String> {
        let path = wide(path);
        // SAFETY: NUL-terminated path of a key under HKCU.
        check(unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, path.as_ptr()) })
    }

    fn delete_default(path: &str) -> Result<(), String> {
        let (path, name) = (wide(path), wide(DEFAULT));
        // SAFETY: NUL-terminated strings, only read by the call.
        check(unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, path.as_ptr(), name.as_ptr()) })
    }

    /// Whether `discord://` links are currently ours. Blocking.
    pub fn current() -> bool {
        matches!(read(COMMAND, DEFAULT), Ok(Some(c)) if is_ours(&c))
    }

    /// Registers or restores. Blocking.
    pub fn set_enabled(on: bool) -> Result<bool, String> {
        let registered = read(COMMAND, DEFAULT)?;
        if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            // Remember what was there, unless it is already ours.
            if !registered.as_deref().is_some_and(is_ours) {
                let created = !key_exists(ROOT);
                write(BACKUP, PREVIOUS, registered.as_deref().unwrap_or_default())?;
                write(BACKUP, CREATED, if created { "1" } else { "0" })?;
                if created {
                    write(ROOT, DEFAULT, "URL:Discord Protocol")?;
                }
            }
            if read(ROOT, "URL Protocol")?.is_none() {
                write(ROOT, "URL Protocol", "")?;
            }
            write(COMMAND, DEFAULT, &command_for(&exe.to_string_lossy()))?;
        } else {
            let previous = read(BACKUP, PREVIOUS)?;
            let created = read(BACKUP, CREATED)?.as_deref() == Some("1");
            match undo(registered.as_deref(), previous.as_deref(), created) {
                Undo::Leave => {}
                Undo::Restore(command) => write(COMMAND, DEFAULT, &command)?,
                Undo::RemoveKey => delete_key(ROOT)?,
                Undo::RemoveCommand => delete_default(COMMAND)?,
            }
            delete_key(BACKUP)?;
        }
        Ok(current())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OURS: &str = r#""C:\Apps\Ferrocord\ferrocord.exe" --url "%1""#;
    const THEIRS: &str = r#""C:\Discord\Discord.exe" --url -- "%1""#;

    #[test]
    fn recognises_our_command_only() {
        assert_eq!(command_for(r"C:\Apps\Ferrocord\ferrocord.exe"), OURS);
        assert!(is_ours(OURS));
        assert!(!is_ours(THEIRS));
        assert!(!is_ours(r#""C:\Other\app.exe" --url "%1""#));
    }

    #[test]
    fn turning_it_off_puts_back_what_was_there() {
        assert_eq!(
            undo(Some(OURS), Some(THEIRS), false),
            Undo::Restore(THEIRS.into())
        );
        assert_eq!(undo(Some(OURS), Some(""), true), Undo::RemoveKey);
        assert_eq!(undo(Some(OURS), None, false), Undo::RemoveCommand);
        // Taken over by someone else, or already gone.
        assert_eq!(undo(Some(THEIRS), Some(""), true), Undo::Leave);
        assert_eq!(undo(None, Some(THEIRS), false), Undo::Leave);
    }
}
