// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The logical cameras of a HAL, read from the static metadata of each camera.

use camera_hal::{
    camera_info, camera_metadata_ro_entry_t, camera_metadata_t,
    camera_metadata_tag_ANDROID_LOGICAL_MULTI_CAMERA_PHYSICAL_IDS, camera_module_t, find_camera_metadata_ro_entry,
};
use log::warn;

use crate::torch::LogicalCameras;

/// The logical cameras of the HAL, read from `android.logicalMultiCamera.physicalIds`. The HAL
/// has to be initialized.
pub fn logical_cameras(module: &camera_module_t) -> LogicalCameras {
    let mut logical = LogicalCameras::default();
    let (Some(count), Some(info)) = (module.get_number_of_cameras, module.get_camera_info) else {
        return logical;
    };
    // SAFETY: `get_number_of_cameras` is called without arguments, on an initialized HAL.
    for id in 0..unsafe { count() } {
        // SAFETY: an all-zero `camera_info` is valid: it contains integers and null pointers.
        let mut camera: camera_info = unsafe { std::mem::zeroed() };
        // SAFETY: `camera` is a writable `camera_info` and `id` is below the camera count.
        if unsafe { info(id, &raw mut camera) } != 0 {
            warn!("The info of camera {id} cannot be read");
            continue;
        }
        let physical = physical_cameras(camera.static_camera_characteristics);
        if !physical.is_empty() {
            logical.insert(id.to_string(), physical);
        }
    }
    logical
}

/// The ids of the physical cameras a camera is made of. Empty for a physical camera.
fn physical_cameras(characteristics: *const camera_metadata_t) -> Vec<String> {
    if characteristics.is_null() {
        return Vec::new();
    }
    // SAFETY: an all-zero entry is valid: integers and a null pointer in the data union.
    let mut entry: camera_metadata_ro_entry_t = unsafe { std::mem::zeroed() };
    // SAFETY: `characteristics` is the static metadata from `get_camera_info`, valid for the life
    // of the HAL. `entry` is writable.
    let found = unsafe {
        find_camera_metadata_ro_entry(characteristics, camera_metadata_tag_ANDROID_LOGICAL_MULTI_CAMERA_PHYSICAL_IDS, &raw mut entry)
    };
    if found != 0 {
        return Vec::new();
    }
    // SAFETY: the tag has the type byte. `u8_` is the active field and points to `count` bytes
    // inside `characteristics`.
    parse_physical_ids(unsafe { std::slice::from_raw_parts(entry.data.u8_, entry.count) })
}

/// The ids in `android.logicalMultiCamera.physicalIds`: each one ends with a NUL byte.
fn parse_physical_ids(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|id| !id.is_empty())
        .filter_map(|id| String::from_utf8(id.to_vec()).inspect_err(|e| warn!("Physical camera id is not UTF-8: {e}")).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::parse_physical_ids;

    #[test]
    fn ids_end_with_a_nul_byte() {
        assert_eq!(parse_physical_ids(b"0\x002\x00"), ["0", "2"]);
    }

    #[test]
    fn the_last_id_may_lack_its_nul_byte() {
        assert_eq!(parse_physical_ids(b"0\x0012"), ["0", "12"]);
    }

    #[test]
    fn no_bytes_are_no_ids() {
        assert!(parse_physical_ids(b"").is_empty());
    }

    #[test]
    fn an_id_that_is_not_utf8_is_left_out() {
        assert_eq!(parse_physical_ids(b"0\x00\xff\x002\x00"), ["0", "2"]);
    }
}
