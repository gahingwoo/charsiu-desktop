// SPDX-License-Identifier: GPL-2.0-only
//
// 0.4.0 and older installed for one account, in %LOCALAPPDATA%\Charsiu
// Desktop. The setup takes away the copies of the accounts that are signed in
// (nsis-hooks.nsh); the copy of any other account goes here, at the app's
// first start in it, with that copy's own uninstaller. Run silently it keeps
// the settings and chats, which this version goes on using.

use std::path::{Path, PathBuf};

/// The old copy's uninstaller, when `exe` is the one installed for everybody.
#[cfg_attr(not(windows), allow(dead_code))]
fn uninstaller(exe: &Path, program_files: &Path, local_app_data: &Path) -> Option<PathBuf> {
    let u = local_app_data.join("Charsiu Desktop").join("uninstall.exe");
    (exe.starts_with(program_files) && u.is_file()).then_some(u)
}

#[cfg(windows)]
pub fn remove() {
    // never a program out of the user's own folder with administrator rights
    if crate::elevate::is_elevated() {
        return;
    }
    let dir = |n| std::env::var_os(n).map(PathBuf::from);
    let (Ok(exe), Some(pf), Some(local)) = (
        std::env::current_exe(),
        dir("ProgramFiles"),
        dir("LOCALAPPDATA"),
    ) else {
        return;
    };
    if let Some(u) = uninstaller(&exe, &pf, &local) {
        // not waited for; if it fails, the next start tries again
        let _ = std::process::Command::new(u).arg("/S").spawn();
    }
}

#[cfg(not(windows))]
pub fn remove() {}

#[cfg(test)]
mod tests {
    use super::uninstaller;

    #[test]
    fn only_from_program_files_and_only_when_there() {
        let t = std::env::temp_dir().join(format!("charsiu-old-copy-{}", std::process::id()));
        let (pf, local) = (t.join("pf"), t.join("local"));
        let exe = pf.join("Charsiu Desktop").join("charsiu-desktop.exe");
        assert_eq!(uninstaller(&exe, &pf, &local), None);
        let old = local.join("Charsiu Desktop");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("uninstall.exe"), b"x").unwrap();
        assert_eq!(
            uninstaller(&exe, &pf, &local),
            Some(old.join("uninstall.exe"))
        );
        // the old copy itself, or a build out of target/
        assert_eq!(
            uninstaller(&old.join("charsiu-desktop.exe"), &pf, &local),
            None
        );
        std::fs::remove_dir_all(&t).unwrap();
    }
}
