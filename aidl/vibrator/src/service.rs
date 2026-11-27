// SPDX-FileCopyrightText: 2025 The LineageOS Project
// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! The vibrator service called by the system.

use std::{io, sync::Mutex, time::Instant};

use android_hardware_vibrator::aidl::android::hardware::vibrator::{
    Braking::Braking,
    CompositeEffect::CompositeEffect,
    CompositePrimitive::CompositePrimitive,
    CompositePwleV2::CompositePwleV2,
    Effect::Effect,
    EffectStrength::EffectStrength,
    FrequencyAccelerationMapEntry::FrequencyAccelerationMapEntry,
    IVibrator::{
        BnVibrator, IVibrator, CAP_AMPLITUDE_CONTROL, CAP_ON_CALLBACK, CAP_PERFORM_CALLBACK,
    },
    IVibratorCallback::IVibratorCallback,
    PrimitivePwle::PrimitivePwle,
    VendorEffect::VendorEffect,
};
use binder::{BinderFeatures, ExceptionCode, Interface, Status, Strong};
use log::{error, info, warn};

use crate::{
    amplitude::Amplitude,
    completion::CompletionNotifier,
    controller::Controller,
    effect::{self, Prebaked},
    haptics::{Haptics, HapticsError, PlayTime, Timeout},
};

const CAPABILITIES: i32 = CAP_ON_CALLBACK | CAP_PERFORM_CALLBACK | CAP_AMPLITUDE_CONTROL;

/// A step of registering the service that failed, with the error that caused it.
#[derive(Debug, thiserror::Error)]
pub enum RegisterError {
    /// Spawning the thread that calls the completion callbacks failed.
    #[error("cannot start the completion thread: {0}")]
    StartCompletionThread(#[source] io::Error),
    /// Adding the service to the service manager failed.
    #[error("cannot register the service: {0}")]
    AddService(#[source] Status),
}

/// Registers the vibrator service, which plays the requests of the system on `haptics`.
///
/// # Errors
///
/// The step of registering that failed.
pub fn register<H: Haptics + 'static>(haptics: H) -> Result<(), RegisterError> {
    let vibrator = Vibrator::new(haptics).map_err(RegisterError::StartCompletionThread)?;
    let service = BnVibrator::new_binder(vibrator, BinderFeatures::default());
    let instance = format!("{}/default", <Vibrator<H> as IVibrator>::get_descriptor());
    binder::add_service(&instance, service.as_binder())
        .map_err(|code| RegisterError::AddService(code.into()))?;
    info!("Registered as {instance}");
    Ok(())
}

struct Vibrator<H> {
    controller: Mutex<Controller<H>>,
    completions: CompletionNotifier,
}

impl<H: Haptics> Vibrator<H> {
    fn new(haptics: H) -> io::Result<Self> {
        Ok(Self {
            controller: Mutex::new(Controller::new(haptics)),
            completions: CompletionNotifier::start()?,
        })
    }

    fn with_controller<T>(&self, call: impl FnOnce(&mut Controller<H>) -> T) -> T {
        call(
            &mut self
                .controller
                .lock()
                .expect("a panic aborts the service, so no lock is poisoned"),
        )
    }

    fn play(
        &self,
        callback: Option<&Strong<dyn IVibratorCallback>>,
        request: impl FnOnce(&mut Controller<H>) -> Result<PlayTime, HapticsError>,
    ) -> binder::Result<PlayTime> {
        let play_time = self.with_controller(request).map_err(report_failure)?;
        if let Some(callback) = callback.cloned() {
            self.completions.notify_after(play_time, move || call_on_complete(&callback));
        }
        Ok(play_time)
    }
}

fn call_on_complete(callback: &Strong<dyn IVibratorCallback>) {
    if let Err(status) = callback.onComplete() {
        warn!("Cannot call the completion callback: {status}");
    }
}

fn report_failure(error: HapticsError) -> Status {
    error!("{error}");
    service_specific()
}

fn reply_millis(play_time: PlayTime) -> binder::Result<i32> {
    play_time.millis().map_err(|error| {
        error!("The play time {play_time:?} does not fit the reply: {error}");
        service_specific()
    })
}

fn service_specific() -> Status {
    Status::new_exception(ExceptionCode::SERVICE_SPECIFIC, None)
}

fn unsupported<T>() -> binder::Result<T> {
    Err(Status::new_exception(ExceptionCode::UNSUPPORTED_OPERATION, None))
}

fn illegal_argument() -> Status {
    Status::new_exception(ExceptionCode::ILLEGAL_ARGUMENT, None)
}

impl<H: Haptics + 'static> Interface for Vibrator<H> {}

impl<H: Haptics + 'static> IVibrator for Vibrator<H> {
    fn getCapabilities(&self) -> binder::Result<i32> {
        Ok(CAPABILITIES)
    }

    fn off(&self) -> binder::Result<()> {
        self.with_controller(Controller::off).map_err(report_failure)
    }

    fn on(
        &self,
        timeout_ms: i32,
        callback: Option<&Strong<dyn IVibratorCallback>>,
    ) -> binder::Result<()> {
        let timeout = Timeout::from_millis(timeout_ms).map_err(|_negative| illegal_argument())?;
        self.play(callback, |controller| controller.on(timeout)).map(|_play_time| ())
    }

    fn perform(
        &self,
        effect: Effect,
        strength: EffectStrength,
        callback: Option<&Strong<dyn IVibratorCallback>>,
    ) -> binder::Result<i32> {
        let Some(prebaked) = Prebaked::for_effect(effect, strength) else {
            return unsupported();
        };
        self.play(callback, |controller| controller.perform(prebaked, Instant::now()))
            .and_then(reply_millis)
    }

    fn getSupportedEffects(&self) -> binder::Result<Vec<Effect>> {
        Ok(effect::supported_effects())
    }

    fn setAmplitude(&self, amplitude: f32) -> binder::Result<()> {
        let level = Amplitude::new(amplitude).ok_or_else(illegal_argument)?.level();
        self.with_controller(|controller| controller.set_amplitude(level)).map_err(report_failure)
    }

    fn setExternalControl(&self, _enabled: bool) -> binder::Result<()> {
        unsupported()
    }

    fn getCompositionDelayMax(&self) -> binder::Result<i32> {
        unsupported()
    }

    fn getCompositionSizeMax(&self) -> binder::Result<i32> {
        unsupported()
    }

    fn getSupportedPrimitives(&self) -> binder::Result<Vec<CompositePrimitive>> {
        Ok(Vec::new())
    }

    fn getPrimitiveDuration(&self, _primitive: CompositePrimitive) -> binder::Result<i32> {
        unsupported()
    }

    fn compose(
        &self,
        _composite: &[CompositeEffect],
        _callback: Option<&Strong<dyn IVibratorCallback>>,
    ) -> binder::Result<()> {
        unsupported()
    }

    fn getSupportedAlwaysOnEffects(&self) -> binder::Result<Vec<Effect>> {
        unsupported()
    }

    fn alwaysOnEnable(
        &self,
        _id: i32,
        _effect: Effect,
        _strength: EffectStrength,
    ) -> binder::Result<()> {
        unsupported()
    }

    fn alwaysOnDisable(&self, _id: i32) -> binder::Result<()> {
        unsupported()
    }

    fn getResonantFrequency(&self) -> binder::Result<f32> {
        unsupported()
    }

    fn getQFactor(&self) -> binder::Result<f32> {
        unsupported()
    }

    fn getFrequencyResolution(&self) -> binder::Result<f32> {
        unsupported()
    }

    fn getFrequencyMinimum(&self) -> binder::Result<f32> {
        unsupported()
    }

    fn getBandwidthAmplitudeMap(&self) -> binder::Result<Vec<f32>> {
        unsupported()
    }

    fn getPwlePrimitiveDurationMax(&self) -> binder::Result<i32> {
        unsupported()
    }

    fn getPwleCompositionSizeMax(&self) -> binder::Result<i32> {
        unsupported()
    }

    fn getSupportedBraking(&self) -> binder::Result<Vec<Braking>> {
        unsupported()
    }

    fn composePwle(
        &self,
        _composite: &[PrimitivePwle],
        _callback: Option<&Strong<dyn IVibratorCallback>>,
    ) -> binder::Result<()> {
        unsupported()
    }

    fn performVendorEffect(
        &self,
        _vendor_effect: &VendorEffect,
        _callback: Option<&Strong<dyn IVibratorCallback>>,
    ) -> binder::Result<()> {
        unsupported()
    }

    fn getFrequencyToOutputAccelerationMap(
        &self,
    ) -> binder::Result<Vec<FrequencyAccelerationMapEntry>> {
        unsupported()
    }

    fn getPwleV2PrimitiveDurationMaxMillis(&self) -> binder::Result<i32> {
        unsupported()
    }

    fn getPwleV2CompositionSizeMax(&self) -> binder::Result<i32> {
        unsupported()
    }

    fn getPwleV2PrimitiveDurationMinMillis(&self) -> binder::Result<i32> {
        unsupported()
    }

    fn composePwleV2(
        &self,
        _composite: &CompositePwleV2,
        _callback: Option<&Strong<dyn IVibratorCallback>>,
    ) -> binder::Result<()> {
        unsupported()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorded_haptics::{RecordedHaptics, PLAY_TIME};

    fn vibrator(haptics: RecordedHaptics) -> Vibrator<RecordedHaptics> {
        Vibrator::new(haptics).expect("the completion thread starts")
    }

    fn exception<T>(result: binder::Result<T>) -> Option<ExceptionCode> {
        result.err().as_ref().map(Status::exception_code)
    }

    #[test]
    fn reports_effects_without_a_pattern_as_unsupported() {
        let vibrator = vibrator(RecordedHaptics::default());
        let result = vibrator.perform(Effect::RINGTONE_1, EffectStrength::MEDIUM, None);
        assert_eq!(exception(result), Some(ExceptionCode::UNSUPPORTED_OPERATION));
    }

    #[test]
    fn rejects_a_negative_timeout() {
        let vibrator = vibrator(RecordedHaptics::default());
        assert_eq!(exception(vibrator.on(-1, None)), Some(ExceptionCode::ILLEGAL_ARGUMENT));
    }

    #[test]
    fn rejects_a_zero_amplitude() {
        let vibrator = vibrator(RecordedHaptics::default());
        assert_eq!(exception(vibrator.setAmplitude(0.0)), Some(ExceptionCode::ILLEGAL_ARGUMENT));
    }

    #[test]
    fn reports_a_failing_off_as_service_specific() {
        let vibrator = vibrator(RecordedHaptics { fails_off: true, ..RecordedHaptics::default() });
        assert_eq!(exception(vibrator.off()), Some(ExceptionCode::SERVICE_SPECIFIC));
    }

    #[test]
    fn replies_the_play_time_of_a_performed_effect() {
        let vibrator = vibrator(RecordedHaptics::default());
        let result = vibrator.perform(Effect::CLICK, EffectStrength::MEDIUM, None);
        assert_eq!(result.ok(), PLAY_TIME.millis().ok());
    }

    #[test]
    fn accepts_a_null_callback() {
        let vibrator = vibrator(RecordedHaptics::default());
        assert!(vibrator.on(100, None).is_ok());
    }
}
