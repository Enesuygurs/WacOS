use super::*;
use comum::windows::Win32::{
    System::{DataExchange::*, Memory::*, Ole::*},
    UI::Shell::Common::ITEMIDLIST,
};
use std::os::windows::ffi::OsStrExt;

pub(super) fn copy(paths: &[PathBuf]) -> comum::windows::core::Result<()> {
    let list = paths
        .iter()
        .flat_map(|p| p.as_os_str().encode_wide().chain([0]))
        .chain([0])
        .collect::<Vec<_>>();
    unsafe {
        OpenClipboard(ui::wnd())?;
        let result = (|| {
            let header = std::mem::size_of::<DROPFILES>();
            let bytes = header + list.len() * 2;
            let block = GlobalAlloc(GMEM_MOVEABLE, bytes)?;
            let ptr = GlobalLock(block);
            if ptr.is_null() {
                let _ = GlobalFree(block);
                return Err(comum::windows::core::Error::from_win32());
            }
            let drop = DROPFILES {
                pFiles: header as u32,
                fWide: TRUE,
                ..Default::default()
            };
            ptr.cast::<DROPFILES>().write(drop);
            std::ptr::copy_nonoverlapping(
                list.as_ptr(),
                ptr.cast::<u8>().add(header).cast(),
                list.len(),
            );
            let _ = GlobalUnlock(block);
            let result =
                EmptyClipboard().and_then(|_| SetClipboardData(CF_HDROP.0 as u32, HANDLE(block.0)));
            if result.is_err() {
                let _ = GlobalFree(block);
            }
            result.map(|_| ())
        })();
        let _ = CloseClipboard();
        result
    }
}

fn data_object(paths: &[PathBuf]) -> comum::windows::core::Result<IDataObject> {
    unsafe {
        let mut ids = Vec::new();
        let result = (|| {
            for path in paths {
                let name = path
                    .as_os_str()
                    .encode_wide()
                    .chain([0])
                    .collect::<Vec<_>>();
                let mut id = std::ptr::null_mut::<ITEMIDLIST>();
                SHParseDisplayName(pc(&name), None, &mut id, 0, None)?;
                ids.push(id as *const ITEMIDLIST);
            }
            SHCreateShellItemArrayFromIDLists(&ids)?.BindToHandler(None, &BHID_DataObject)
        })();
        for id in ids {
            CoTaskMemFree(Some(id.cast()));
        }
        result
    }
}

pub(super) fn drag(paths: &[PathBuf]) -> comum::windows::core::Result<()> {
    let object = data_object(paths)?;
    unsafe {
        let _ = ReleaseCapture();
        SHDoDragDrop(ui::wnd(), &object, None, DROPEFFECT_COPY).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drag_object_supplies_hdrop_across_staging_folders() -> archive::Result<()> {
        let root = tempfile::tempdir()?;
        let left = root.path().join("a");
        let right = root.path().join("b");
        std::fs::create_dir(&left)?;
        std::fs::create_dir(&right)?;
        let paths = [left.join("hello.txt"), right.join("hello.txt")];
        for path in &paths {
            std::fs::write(path, b"staging")?;
        }
        unsafe {
            OleInitialize(None)?;
            let result = (|| -> archive::Result<()> {
                let object = data_object(&paths)?;
                let format = FORMATETC {
                    cfFormat: CF_HDROP.0,
                    lindex: -1,
                    dwAspect: DVASPECT_CONTENT.0,
                    tymed: TYMED_HGLOBAL.0 as u32,
                    ptd: std::ptr::null_mut(),
                };
                let mut storage = object.GetData(&format)?;
                let global = storage.u.hGlobal;
                let ptr = GlobalLock(global);
                let mut actual = Vec::new();
                if !ptr.is_null() {
                    let drop = HDROP(ptr);
                    for i in 0..DragQueryFileW(drop, u32::MAX, None) {
                        let mut data = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                        DragQueryFileW(drop, i, Some(&mut data));
                        actual.push(PathBuf::from(comum::from_w(&data)));
                    }
                    let _ = GlobalUnlock(global);
                }
                ReleaseStgMedium(&mut storage);
                // Shell data objects can return long names for paths passed with an 8.3 alias.
                let canonical = |paths: &[PathBuf]| paths.iter().map(std::fs::canonicalize).collect::<std::io::Result<Vec<_>>>();
                assert_eq!(canonical(&actual)?, canonical(&paths)?);
                Ok(())
            })();
            OleUninitialize();
            result
        }
    }
}
