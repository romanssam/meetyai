use std::path::Path;

use rusqlite::{Connection, MAIN_DB, OpenFlags, backup::NO_PROGRESS};

use super::Result;

pub(super) fn before_calendar(path: &Path) -> Result<()> {
    let source = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let target = tempfile::Builder::new()
        .prefix("knowledge-before-v6-")
        .suffix(".sqlite3")
        .tempfile_in(parent)?
        .into_temp_path();
    #[cfg(windows)]
    copy_access(path, &target)?;
    source.backup(MAIN_DB, &target, NO_PROGRESS)?;
    target.keep()?;
    Ok(())
}

#[cfg(windows)]
fn copy_access(source: &Path, target: &Path) -> Result<()> {
    use windows::Win32::Security::{
        DACL_SECURITY_INFORMATION, GetFileSecurityW, PROTECTED_DACL_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, SetFileSecurityW,
    };
    use windows::core::HSTRING;
    let source = HSTRING::from(source);
    let target = HSTRING::from(target);
    let mut size = 0;
    let info = DACL_SECURITY_INFORMATION;
    unsafe {
        let _ = GetFileSecurityW(&source, info.0, None, 0, &mut size);
        if size == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut data = vec![0_u32; (size as usize).div_ceil(4)];
        let descriptor = PSECURITY_DESCRIPTOR(data.as_mut_ptr().cast());
        GetFileSecurityW(&source, info.0, Some(descriptor), size, &mut size).ok()?;
        SetFileSecurityW(
            &target,
            info | PROTECTED_DACL_SECURITY_INFORMATION,
            descriptor,
        )
        .ok()?;
    }
    Ok(())
}
