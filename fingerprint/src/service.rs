// SPDX-FileCopyrightText: 2024 The LineageOS Project
// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The fingerprint service called by the system, and the sensor it describes.

mod session_binder;

use std::{fmt::Display, io, path::PathBuf, sync::mpsc, thread};

use android_hardware_biometrics_common::aidl::android::hardware::biometrics::common::{
    CommonProps::CommonProps, ComponentInfo::ComponentInfo, SensorStrength::SensorStrength,
};
use android_hardware_biometrics_fingerprint::aidl::android::hardware::biometrics::fingerprint::{
    FingerprintSensorType::FingerprintSensorType,
    IFingerprint::{BnFingerprint, IFingerprint},
    ISession::{BnSession, ISession},
    ISessionCallback::ISessionCallback,
    SensorLocation::SensorLocation,
    SensorProps::SensorProps,
};
use android_hardware_biometrics_fingerprint_nothingprops::fingerprint as properties;
use binder::{BinderFeatures, ExceptionCode, Interface, Status, Strong};
use log::{info, warn};

use self::session_binder::SessionBinder;
use crate::{
    device::FingerprintDevice,
    fod::PANEL_DIR,
    inbox::{Inbox, InboxSender},
    lockout::TIMED_LOCKOUT,
    session::{Input, LoopConfig, SessionLoop},
};

const SENSOR_ID: i32 = 0;
const SENSOR_STRENGTH: SensorStrength = SensorStrength::STRONG;
const MAX_ENROLLMENTS_PER_USER: i32 = 4;
const HW_COMPONENT_ID: &str = "fingerprintSensor";
const HW_VERSION: &str = "vendor/model/revision";
const FW_VERSION: &str = "1.01";
const SERIAL_NUMBER: &str = "00000001";
const SW_COMPONENT_ID: &str = "matchingAlgorithm";
const SW_VERSION: &str = "vendor/version/revision";

/// A step of registering the service that failed, with the error that caused it.
#[derive(Debug, thiserror::Error)]
pub enum RegisterError {
    /// Spawning the thread of the session loop failed.
    #[error("cannot start the session loop: {0}")]
    StartSessionLoop(#[source] io::Error),
    /// Adding the service to the service manager failed.
    #[error("cannot register the service: {0}")]
    AddService(#[source] Status),
}

/// Registers the fingerprint service. Its session loop drives `device` and reads the calls of the
/// service and the messages of `device` from `inbox`.
///
/// # Errors
///
/// The step of registering that failed.
pub fn register<D: FingerprintDevice>(device: D, inbox: Inbox) -> Result<(), RegisterError> {
    let fingerprint = Fingerprint::new(inbox.sender());
    let config = LoopConfig { panel_dir: PathBuf::from(PANEL_DIR), timed_lockout: TIMED_LOCKOUT };
    let _detached_for_the_life_of_the_process = thread::Builder::new()
        .name("fingerprint-session".into())
        .spawn(move || SessionLoop::new(device, inbox, config).run())
        .map_err(RegisterError::StartSessionLoop)?;
    let service = BnFingerprint::new_binder(fingerprint, BinderFeatures::default());
    let instance = format!("{}/default", <Fingerprint as IFingerprint>::get_descriptor());
    binder::add_service(&instance, service.as_binder())
        .map_err(|code| RegisterError::AddService(code.into()))?;
    info!("Registered as {instance}");
    Ok(())
}

struct Fingerprint {
    inbox: InboxSender,
    sensor_type: FingerprintSensorType,
    max_enrollments_per_user: i32,
}

impl Fingerprint {
    fn new(inbox: InboxSender) -> Self {
        Self {
            inbox,
            sensor_type: parse_sensor_type(read_property("type", properties::r#type()).as_deref()),
            max_enrollments_per_user: read_property(
                "max_enrollments_per_user",
                properties::max_enrollments_per_user(),
            )
            .unwrap_or(MAX_ENROLLMENTS_PER_USER),
        }
    }
}

impl Interface for Fingerprint {}

impl IFingerprint for Fingerprint {
    fn getSensorProps(&self) -> binder::Result<Vec<SensorProps>> {
        let location = parse_sensor_location(
            read_property("sensor_location", properties::sensor_location()).as_deref(),
        );
        info!("Sensor type: {:?} location: {location:?}", self.sensor_type);
        Ok(vec![SensorProps {
            commonProps: CommonProps {
                sensorId: SENSOR_ID,
                sensorStrength: SENSOR_STRENGTH,
                maxEnrollmentsPerUser: self.max_enrollments_per_user,
                componentInfo: component_info(),
            },
            sensorType: self.sensor_type,
            sensorLocations: vec![location],
            supportsNavigationGestures: false,
            supportsDetectInteraction: false,
            halHandlesDisplayTouches: false,
            halControlsIllumination: false,
            touchDetectionParameters: None,
        }])
    }

    fn createSession(
        &self,
        _sensor_id: i32,
        user_id: i32,
        callback: &Strong<dyn ISessionCallback>,
    ) -> binder::Result<Strong<dyn ISession>> {
        let (opened, id) = mpsc::sync_channel(1);
        self.inbox
            .send(Input::Open { user_id, callback: callback.clone(), opened })
            .map_err(|_stopped| Status::new_exception(ExceptionCode::ILLEGAL_STATE, None))?;
        let id = id
            .recv()
            .map_err(|_stopped| Status::new_exception(ExceptionCode::ILLEGAL_STATE, None))?;
        let id = id.unwrap_or_else(|already_open| panic!("{already_open}"));
        let session = SessionBinder::new(id, self.inbox.clone());
        Ok(BnSession::new_binder(session, BinderFeatures::default()))
    }
}

fn component_info() -> Vec<ComponentInfo> {
    vec![
        ComponentInfo {
            componentId: HW_COMPONENT_ID.into(),
            hardwareVersion: HW_VERSION.into(),
            firmwareVersion: FW_VERSION.into(),
            serialNumber: SERIAL_NUMBER.into(),
            softwareVersion: String::new(),
        },
        ComponentInfo {
            componentId: SW_COMPONENT_ID.into(),
            hardwareVersion: String::new(),
            firmwareVersion: String::new(),
            serialNumber: String::new(),
            softwareVersion: SW_VERSION.into(),
        },
    ]
}

/// The value of property `name`, or `None` if it is unset or cannot be read.
fn read_property<T, E: Display>(name: &str, value: Result<Option<T>, E>) -> Option<T> {
    value.inspect_err(|error| warn!("Cannot read the {name} property: {error}")).ok().flatten()
}

/// The sensor type named by `ro.vendor.fingerprint.type`, rear for an unset property.
fn parse_sensor_type(name: Option<&str>) -> FingerprintSensorType {
    match name {
        None | Some("" | "default" | "rear") => FingerprintSensorType::REAR,
        Some("udfps") => FingerprintSensorType::UNDER_DISPLAY_ULTRASONIC,
        Some("udfps_optical") => FingerprintSensorType::UNDER_DISPLAY_OPTICAL,
        Some("side") => FingerprintSensorType::POWER_BUTTON,
        Some("home") => FingerprintSensorType::HOME_BUTTON,
        Some(_) => FingerprintSensorType::UNKNOWN,
    }
}

/// The location in `ro.vendor.fingerprint.sensor_location`, as `<x>|<y>|<radius>|<display>` in
/// pixels with an optional display. The parser sets a coordinate that is not a number to 0.
fn parse_sensor_location(location: Option<&str>) -> SensorLocation {
    let Some(location) = location else { return SensorLocation::default() };
    let parts: Vec<&str> = location.split('|').collect();
    let (coordinates, display) = match parts.as_slice() {
        [x, y, radius] => ([x, y, radius], None),
        [x, y, radius, display] => ([x, y, radius], Some(display)),
        _ => {
            if !location.is_empty() {
                warn!("Invalid sensor location input (x|y|radius|display): {location}");
            }
            return SensorLocation::default();
        }
    };
    let [x, y, radius] = coordinates.map(|coordinate| coordinate.parse().unwrap_or_default());
    SensorLocation {
        sensorLocationX: x,
        sensorLocationY: y,
        sensorRadius: radius,
        display: display.map(|display| (*display).to_owned()).unwrap_or_default(),
        ..SensorLocation::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_sensor_location_with_and_without_display() {
        let location = parse_sensor_location(Some("540|2186|93"));
        assert_eq!(
            (location.sensorLocationX, location.sensorLocationY, location.sensorRadius),
            (540, 2186, 93)
        );
        assert_eq!(location.display, "");
        assert_eq!(parse_sensor_location(Some("1|2|3|local:0")).display, "local:0");
    }

    #[test]
    fn leaves_invalid_sensor_locations_at_zero() {
        let short = parse_sensor_location(Some("540|2186"));
        assert_eq!((short.sensorLocationX, short.sensorRadius), (0, 0));
        let unparsable = parse_sensor_location(Some("x|2186|93"));
        assert_eq!((unparsable.sensorLocationX, unparsable.sensorLocationY), (0, 2186));
        assert_eq!(parse_sensor_location(None).sensorRadius, 0);
    }

    #[test]
    fn reads_an_unset_sensor_type_as_rear() {
        assert_eq!(parse_sensor_type(None), FingerprintSensorType::REAR);
        assert_eq!(parse_sensor_type(Some("")), FingerprintSensorType::REAR);
        assert_eq!(
            parse_sensor_type(Some("udfps_optical")),
            FingerprintSensorType::UNDER_DISPLAY_OPTICAL
        );
        assert_eq!(parse_sensor_type(Some("optical")), FingerprintSensorType::UNKNOWN);
    }
}
