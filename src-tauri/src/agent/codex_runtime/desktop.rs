use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

// 旧配置中的桌面端散列路径作为渠道选择。显式固定文件才保留版本目录。
pub(crate) const FIXED: &str = "fixed:";

pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    a.iter().count() == b.iter().count()
        && a.iter()
            .zip(b.iter())
            .all(|(x, y)| x.eq_ignore_ascii_case(y))
}

pub(crate) fn is_desktop_path(root: &Path, path: &Path) -> bool {
    path.parent().and_then(Path::file_name).is_some_and(|hash| {
        same_path(
            path,
            &root.join("OpenAI/Codex/bin").join(hash).join("codex.exe"),
        )
    })
}

// 仅使用包中的程序作为匹配依据。WindowsApps 内的 exe 不能直接启动。
#[cfg(windows)]
fn packaged_exe() -> Option<PathBuf> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let packages = RegKey::predef(HKEY_CURRENT_USER).open_subkey(
        r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages"
    ).ok()?;
    packages
        .enum_keys()
        .flatten()
        .filter(|name| name.starts_with("OpenAI.Codex_") && name.ends_with("__2p2nqsd0c76g0"))
        .filter_map(|name| {
            let root: String = packages
                .open_subkey(name)
                .ok()?
                .get_value("PackageRootFolder")
                .ok()?;
            let exe = PathBuf::from(root).join("app/resources/codex.exe");
            exe.is_file().then_some(exe)
        })
        .max_by_key(|exe| fs::metadata(exe).and_then(|m| m.modified()).ok())
}

// 只读 PE 文件头，避免每次发消息都扫描数百 MB。用于版本匹配，不用于签名校验。
fn image(path: &Path) -> Option<(u64, [u8; 4096])> {
    let mut file = fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut head = [0; 4096];
    file.read_exact(&mut head).ok()?;
    if &head[..2] != b"MZ" {
        return None;
    }
    let pe = u32::from_le_bytes(head[60..64].try_into().ok()?) as usize;
    let header = head.get(pe..)?.get(..24)?;
    if &header[..4] != b"PE\0\0" {
        return None;
    }
    let sections = u16::from_le_bytes(header[6..8].try_into().ok()?) as usize;
    let start = pe + 24 + u16::from_le_bytes(header[20..22].try_into().ok()?) as usize;
    if sections == 0 {
        return None;
    }
    for section in head.get(start..start + sections * 40)?.chunks_exact(40) {
        let size = u32::from_le_bytes(section[16..20].try_into().ok()?) as u64;
        let offset = u32::from_le_bytes(section[20..24].try_into().ok()?) as u64;
        if offset + size > len {
            return None;
        }
    }
    Some((len, head))
}

fn select(root: &Path, packaged: Option<&Path>) -> Option<PathBuf> {
    let reference = packaged.and_then(image);
    fs::read_dir(root.join("OpenAI/Codex/bin"))
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let path = entry
                .path()
                .join(format!("codex{}", std::env::consts::EXE_SUFFIX));
            let signature = image(&path)?;
            let modified = fs::metadata(&path).ok()?.modified().ok();
            Some((Some(&signature) == reference.as_ref(), modified, path))
        })
        .max()
        .map(|(_, _, path)| path)
}

pub(super) fn codex_desktop_executable(root: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    let package = packaged_exe();
    #[cfg(not(windows))]
    let package: Option<PathBuf> = None;
    select(root, package.as_deref())
}

#[cfg(test)]
#[test]
fn package_precedes_newer_files_and_skips_truncated_images() {
    let root = std::env::temp_dir().join(format!("creel-package-{}", std::process::id()));
    let bin = root.join("OpenAI/Codex/bin");
    let put = |name: &str, data: &[u8]| {
        let dir = bin.join(name);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("codex{}", std::env::consts::EXE_SUFFIX));
        fs::write(&file, data).unwrap();
        file
    };
    let mut bytes = [0; 4096];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[60] = 128;
    bytes[128..130].copy_from_slice(b"PE");
    bytes[134] = 1;
    let current = put("a", &bytes);
    bytes[500] = 1;
    let other = put("b", &bytes);
    put("c", b"broken");
    assert_eq!(select(&root, Some(&current)), Some(current.clone()));
    fs::remove_file(current).unwrap();
    assert_eq!(select(&root, None), Some(other));
    fs::remove_dir_all(root).unwrap();
}

#[cfg(all(test, windows))]
#[test]
#[ignore = "requires an installed and initialized Codex Desktop MSIX"]
fn installed_codex_desktop_matches_registered_package() {
    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
    let package = packaged_exe().expect("registered Codex Desktop package");
    let selected = codex_desktop_executable(&root).expect("extracted CLI");
    let expected = image(&package).expect("valid packaged image");
    assert_eq!(image(&selected), Some(expected));
    assert!(is_desktop_path(&root, &selected));
}
