//! "Add to the Start menu" (Windows): a per-user `Ferrocord.lnk` pointing at
//! this executable, made only when the user turns the setting on. The file's
//! existence is the source of truth.

use std::path::{Path, PathBuf};

/// Whether the platform supports the setting.
pub const SUPPORTED: bool = cfg!(windows);

/// The shortcut's path under the user's roaming application data folder.
pub fn path_in(app_data: &Path) -> PathBuf {
    [
        "Microsoft",
        "Windows",
        "Start Menu",
        "Programs",
        "Ferrocord.lnk",
    ]
    .iter()
    .fold(app_data.to_path_buf(), |p, part| p.join(part))
}

fn path() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|d| path_in(d.data_dir()))
}

/// Whether the shortcut is there. Blocking (one `stat`).
pub fn current() -> bool {
    SUPPORTED && path().is_some_and(|p| p.is_file())
}

/// Creates or removes the shortcut. Blocking.
#[cfg(windows)]
pub fn set_enabled(on: bool) -> Result<bool, String> {
    let link =
        path().ok_or_else(|| crate::i18n::tr("cannot locate the Start menu folder").to_owned())?;
    if on {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        create(&link, &exe).map_err(|e| e.to_string())?;
    } else {
        match std::fs::remove_file(&link) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => {}
        }
    }
    Ok(current())
}

#[cfg(not(windows))]
pub fn set_enabled(_on: bool) -> Result<bool, String> {
    Err(crate::i18n::tr("The Start menu shortcut is only supported on Windows").into())
}

/// Writes a shell link at `link` that starts `exe` in its own folder.
#[cfg(windows)]
fn create(link: &Path, exe: &Path) -> windows::core::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize, IPersistFile,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{Interface, PCWSTR};

    let wide = |p: &Path| -> Vec<u16> {
        p.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    };
    let target = wide(exe);
    let folder = wide(exe.parent().unwrap_or(exe));
    let file = wide(link);
    // SAFETY: a successful initialisation is balanced below, after every
    // interface created in between has been released.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let save = || -> windows::core::Result<()> {
        // SAFETY: valid class id; all strings are NUL-terminated and outlive
        // the calls.
        unsafe {
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            shell.SetPath(PCWSTR(target.as_ptr()))?;
            shell.SetWorkingDirectory(PCWSTR(folder.as_ptr()))?;
            shell
                .cast::<IPersistFile>()?
                .Save(PCWSTR(file.as_ptr()), true)
        }
    };
    let result = save();
    if com.is_ok() {
        // SAFETY: balances the successful CoInitializeEx.
        unsafe { CoUninitialize() };
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shortcut_goes_to_the_users_programs() {
        let p = path_in(Path::new("data"));
        assert!(p.ends_with("Start Menu/Programs/Ferrocord.lnk"));
        assert!(p.starts_with("data"));
    }
}
