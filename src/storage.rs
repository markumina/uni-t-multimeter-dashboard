use std::{env, ffi::OsString, fs, path::PathBuf};

const APP: &str = "uni-t-multimeter-dashboard";

#[derive(Clone, Debug, PartialEq)]
pub struct StoragePaths {
    pub settings: PathBuf,
    pub recordings: PathBuf,
}

impl StoragePaths {
    pub fn portable(root: PathBuf) -> Self {
        Self {
            settings: root.join("settings.json"),
            recordings: root.join("recordings"),
        }
    }

    pub fn from_env(data_dir: Option<PathBuf>) -> Result<Self, String> {
        Self::resolve(data_dir, cfg!(target_os = "windows"), |key| {
            env::var_os(key)
        })
    }

    fn resolve(
        data_dir: Option<PathBuf>,
        windows: bool,
        get: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Self, String> {
        if let Some(root) = data_dir {
            return Ok(Self::portable(root));
        }
        let absolute = |key| get(key).map(PathBuf::from).filter(|p| p.is_absolute());
        let missing = || "Cannot locate your user directories. Specify --data-dir DIR.".to_owned();
        if windows {
            let root = absolute("LOCALAPPDATA")
                .or_else(|| absolute("USERPROFILE").map(|p| p.join("AppData/Local")))
                .ok_or_else(missing)?;
            return Ok(Self::portable(root.join(APP)));
        }
        let home = absolute("HOME");
        let config = absolute("XDG_CONFIG_HOME")
            .or_else(|| home.as_ref().map(|p| p.join(".config")))
            .ok_or_else(missing)?;
        let data = absolute("XDG_DATA_HOME")
            .or_else(|| home.as_ref().map(|p| p.join(".local/share")))
            .ok_or_else(missing)?;
        Ok(Self {
            settings: config.join(APP).join("settings.json"),
            recordings: data.join(APP).join("recordings"),
        })
    }

    pub fn prepare(&self) -> Result<(), String> {
        for directory in [self.settings.parent().unwrap(), self.recordings.as_path()] {
            fs::create_dir_all(directory)
                .map_err(|e| format!("Cannot create {}: {e}", directory.display()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/test-data/paths")
    }

    #[test]
    fn portable_directory_preserves_existing_layout() {
        let root = base();
        let paths = StoragePaths::resolve(Some(root.clone()), false, |_| None).unwrap();
        assert_eq!(paths.settings, root.join("settings.json"));
        assert_eq!(paths.recordings, root.join("recordings"));
    }

    #[test]
    fn xdg_paths_override_home_and_relative_values_are_ignored() {
        let root = base();
        let paths = StoragePaths::resolve(None, false, |key| match key {
            "HOME" => Some(root.clone().into_os_string()),
            "XDG_CONFIG_HOME" => Some(root.join("custom-config").into_os_string()),
            "XDG_DATA_HOME" => Some("relative/path".into()),
            _ => None,
        })
        .unwrap();
        assert_eq!(
            paths.settings,
            root.join("custom-config").join(APP).join("settings.json")
        );
        assert_eq!(
            paths.recordings,
            root.join(".local/share").join(APP).join("recordings")
        );
    }

    #[test]
    fn windows_uses_local_application_data() {
        let root = base();
        let paths = StoragePaths::resolve(None, true, |key| {
            (key == "LOCALAPPDATA").then(|| root.clone().into_os_string())
        })
        .unwrap();
        assert_eq!(paths, StoragePaths::portable(root.join(APP)));
        assert!(StoragePaths::resolve(None, false, |_| None).is_err());
    }
}
