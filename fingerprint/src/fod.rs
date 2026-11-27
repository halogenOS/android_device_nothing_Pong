// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The FOD brightness shown by the panel. The HAL asks for it through `force_fod_ui`. The display
//! driver sets `fod_ui` once a committed frame shows it and notifies the processes that poll it.

use std::{
    fs::{File, OpenOptions},
    io,
    os::{
        fd::{AsFd, BorrowedFd},
        unix::fs::FileExt,
    },
    path::{Path, PathBuf},
};

/// The sysfs directory of the primary DSI display.
pub const PANEL_DIR: &str = "/sys/devices/platform/soc/soc:qcom,dsi-display-primary";

/// The panel nodes for the FOD brightness.
#[derive(Debug)]
pub struct FodIllumination {
    force_fod_ui: File,
    fod_ui: File,
}

/// A panel node for the FOD brightness that cannot be opened.
#[derive(Debug, thiserror::Error)]
pub enum FodOpenError {
    /// `force_fod_ui` cannot be opened for writing.
    #[error("cannot open {path}: {error}", path = .0.display(), error = .1)]
    ForceFodUi(PathBuf, #[source] io::Error),
    /// `fod_ui` cannot be opened for reading.
    #[error("cannot open {path}: {error}", path = .0.display(), error = .1)]
    FodUi(PathBuf, #[source] io::Error),
}

impl FodIllumination {
    /// Opens the nodes in `panel_dir`.
    ///
    /// # Errors
    ///
    /// The node that cannot be opened.
    pub fn open_in(panel_dir: &Path) -> Result<Self, FodOpenError> {
        let force_fod_ui = panel_dir.join("force_fod_ui");
        let fod_ui = panel_dir.join("fod_ui");
        Ok(Self {
            force_fod_ui: OpenOptions::new()
                .write(true)
                .open(&force_fod_ui)
                .map_err(|error| FodOpenError::ForceFodUi(force_fod_ui, error))?,
            fod_ui: File::open(&fod_ui).map_err(|error| FodOpenError::FodUi(fod_ui, error))?,
        })
    }

    /// Asks the panel to show the FOD brightness, or to stop showing it.
    ///
    /// # Errors
    ///
    /// The failed write to `force_fod_ui`.
    pub fn request(&self, on: bool) -> io::Result<()> {
        self.force_fod_ui.write_all_at(if on { b"1" } else { b"0" }, 0)
    }

    /// Whether the panel shows the FOD brightness. Reading `fod_ui` also clears the notification
    /// that woke a poll on [`Self::change_notifications`].
    ///
    /// # Errors
    ///
    /// The failed read from `fod_ui`.
    pub fn is_lit(&self) -> io::Result<bool> {
        let mut state = [0];
        self.fod_ui.read_exact_at(&mut state, 0)?;
        Ok(state != *b"0")
    }

    /// The descriptor that becomes ready with `POLLPRI` when `fod_ui` changes.
    pub fn change_notifications(&self) -> BorrowedFd<'_> {
        self.fod_ui.as_fd()
    }
}

#[cfg(test)]
pub mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;

    /// A panel directory with the FOD nodes.
    pub struct Panel(TempDir);

    impl Panel {
        /// A panel whose `fod_ui` reads `fod_ui`.
        pub fn with_fod_ui(fod_ui: &str) -> Self {
            let panel =
                Self(TempDir::new().expect("creating the temporary panel directory failed"));
            panel.write("fod_ui", fod_ui);
            panel.write("force_fod_ui", "0");
            panel
        }

        /// Writes `value` to `node`.
        pub fn write(&self, node: &str, value: &str) {
            fs::write(self.0.path().join(node), value).expect("writing the panel node failed");
        }

        /// The content of `node`.
        pub fn read(&self, node: &str) -> String {
            fs::read_to_string(self.0.path().join(node)).expect("reading the panel node failed")
        }

        /// The panel directory.
        pub fn dir(&self) -> &Path {
            self.0.path()
        }
    }

    #[test]
    fn writes_the_request_to_force_fod_ui() {
        let panel = Panel::with_fod_ui("0");
        let illumination = FodIllumination::open_in(panel.dir()).expect("opening the nodes failed");
        illumination.request(true).expect("writing force_fod_ui failed");
        assert_eq!(panel.read("force_fod_ui"), "1");
        illumination.request(false).expect("writing force_fod_ui failed");
        assert_eq!(panel.read("force_fod_ui"), "0");
    }

    #[test]
    fn reads_whether_the_panel_is_lit() {
        let panel = Panel::with_fod_ui("0");
        let illumination = FodIllumination::open_in(panel.dir()).expect("opening the nodes failed");
        assert!(!illumination.is_lit().expect("reading fod_ui failed"));
        panel.write("fod_ui", "1");
        assert!(illumination.is_lit().expect("reading fod_ui failed"));
    }

    #[test]
    fn names_the_node_that_cannot_be_opened() {
        let panel = Panel::with_fod_ui("0");
        let missing = panel.dir().join("missing");
        assert!(matches!(
            FodIllumination::open_in(&missing),
            Err(FodOpenError::ForceFodUi(path, _)) if path == missing.join("force_fod_ui")
        ));
        fs::remove_file(panel.dir().join("fod_ui")).expect("removing fod_ui failed");
        assert!(matches!(FodIllumination::open_in(panel.dir()), Err(FodOpenError::FodUi(..))));
    }
}
