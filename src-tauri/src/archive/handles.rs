use std::fs::{self, File, OpenOptions};
use std::io::{Error, ErrorKind, Result};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Component, Path};

use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows::Wdk::Storage::FileSystem::{
    FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT,
    FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile,
};
use windows::Win32::Foundation::{
    ERROR_DIR_NOT_EMPTY, HANDLE, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE, RtlNtStatusToDosError,
    UNICODE_STRING,
};
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FILE_STANDARD_INFO, FileDispositionInfo, FileIdInfo, FileStandardInfo,
    GetFileInformationByHandleEx, SYNCHRONIZE, SetFileInformationByHandle,
};
use windows::Win32::System::IO::IO_STATUS_BLOCK;
use windows::core::PWSTR;

pub(crate) struct Root {
    parents: Vec<File>,
}

pub(crate) fn reject_link(file: &File) -> Result<()> {
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(())
}

impl Root {
    pub(crate) fn open(path: &Path, create: bool) -> Result<Self> {
        if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut parents = Vec::new();
        let paths: Vec<_> = path.ancestors().collect();
        let mut options = OpenOptions::new();
        options
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
            .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0);
        for dir in paths.into_iter().rev() {
            let file = match options.open(dir) {
                Err(e) if create && e.kind() == ErrorKind::NotFound => {
                    match fs::create_dir(dir) {
                        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                        result => result?,
                    }
                    options.open(dir)?
                }
                result => result?,
            };
            reject_link(&file)?;
            if !file.metadata()?.is_dir() {
                return Err(ErrorKind::InvalidData.into());
            }
            parents.push(file);
        }
        Ok(Self { parents })
    }

    pub(super) fn directory(&self, name: &str, operation: Operation) -> Result<File> {
        child(self.parents.last().unwrap(), name, true, operation)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Operation {
    Create,
    Delete,
    Read,
}

pub(super) fn track(parent: &File, name: &str, operation: Operation) -> Result<File> {
    match name {
        "system.txt" | "microphone.txt" => {}
        "system.wav" | "microphone.wav" if operation != Operation::Read => {}
        _ => return Err(ErrorKind::InvalidData.into()),
    }
    child(parent, name, false, operation)
}

fn child(parent: &File, name: &str, directory: bool, operation: Operation) -> Result<File> {
    if name.is_empty()
        || name.len() > 80
        || name.contains(['/', '\\', ':', '\0'])
        || matches!(name, "." | "..")
    {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut units: Vec<_> = name.encode_utf16().collect();
    let len = (units.len() * 2) as u16;
    let object_name = UNICODE_STRING {
        Length: len,
        MaximumLength: len,
        Buffer: PWSTR(units.as_mut_ptr()),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: HANDLE(parent.as_raw_handle()),
        ObjectName: &object_name,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        ..Default::default()
    };
    let access = FILE_READ_ATTRIBUTES
        | SYNCHRONIZE
        | match operation {
            Operation::Read => FILE_GENERIC_READ,
            Operation::Create if !directory => FILE_GENERIC_WRITE | DELETE,
            Operation::Create | Operation::Delete => DELETE,
        };
    let kind = if directory {
        FILE_DIRECTORY_FILE
    } else {
        FILE_NON_DIRECTORY_FILE
    };
    let mut raw = HANDLE::default();
    let status = unsafe {
        NtCreateFile(
            &mut raw,
            access,
            &attributes,
            &mut IO_STATUS_BLOCK::default(),
            None,
            FILE_ATTRIBUTE_NORMAL,
            FILE_SHARE_READ,
            if operation == Operation::Create {
                FILE_CREATE
            } else {
                FILE_OPEN
            },
            kind | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            None,
            0,
        )
    };
    if status.is_err() {
        return Err(Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(status) } as i32,
        ));
    }
    let file = unsafe { File::from_raw_handle(raw.0) };
    reject_link(&file)?;
    Ok(file)
}

pub(crate) fn identity(file: &File) -> Result<Vec<u8>> {
    let handle = HANDLE(file.as_raw_handle());
    let mut standard = FILE_STANDARD_INFO::default();
    let mut id = FILE_ID_INFO::default();
    unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileStandardInfo,
            (&raw mut standard).cast(),
            size_of_val(&standard) as u32,
        )?;
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            (&raw mut id).cast(),
            size_of_val(&id) as u32,
        )?;
    }
    if standard.DeletePending || (!standard.Directory && standard.NumberOfLinks != 1) {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::with_capacity(32);
    bytes.extend(id.VolumeSerialNumber.to_le_bytes());
    bytes.extend(id.FileId.Identifier);
    bytes.extend(file.metadata()?.creation_time().to_le_bytes());
    Ok(bytes)
}

pub(super) fn remove(file: &File) -> Result<()> {
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            (&raw const disposition).cast(),
            size_of_val(&disposition) as u32,
        )
        .map_err(|e| {
            if e.code() == ERROR_DIR_NOT_EMPTY.to_hresult() {
                Error::from(ErrorKind::DirectoryNotEmpty)
            } else {
                e.into()
            }
        })
    }
}
