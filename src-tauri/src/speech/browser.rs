use std::path::{Path, PathBuf};

pub fn browser_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    #[cfg(target_os = "windows")]
    {
        candidates.push(PathBuf::from(r"C:\Program Files\Google\Chrome\Application\chrome.exe"));
        candidates.push(PathBuf::from(
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        ));
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            candidates.push(PathBuf::from(local).join(r"Google\Chrome\Application\chrome.exe"));
        }
        candidates.push(PathBuf::from(
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        ));
        candidates.push(PathBuf::from(r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"));
    }
    #[cfg(not(target_os = "windows"))]
    {
        candidates.push(PathBuf::from("/usr/bin/google-chrome"));
        candidates.push(PathBuf::from("/usr/bin/microsoft-edge"));
    }
    candidates
}

pub fn find_browser_in(candidates: &[PathBuf], exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    candidates.iter().find(|path| exists(path)).cloned()
}

pub fn find_browser() -> Option<PathBuf> {
    find_browser_in(&browser_candidates(), |path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_first_browser_that_exists() {
        let candidates = vec![
            PathBuf::from("/missing/chrome"),
            PathBuf::from("/opt/edge"),
            PathBuf::from("/opt/other"),
        ];
        let found = find_browser_in(&candidates, |path| path.ends_with("edge"));
        assert_eq!(found, Some(PathBuf::from("/opt/edge")));
        assert!(find_browser_in(&candidates, |_| false).is_none());
    }
}
