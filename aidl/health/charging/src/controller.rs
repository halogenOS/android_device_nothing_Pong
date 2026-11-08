// SPDX-FileCopyrightText: The halogenOS Project
// SPDX-License-Identifier: Apache-2.0

//! Applies the latest target to the battery each time the target or a power supply changes.

use std::convert::Infallible;

use log::error;
use tokio::sync::watch;

use crate::{
    battery::BatteryLevel,
    charger::{ChargeMode, Charger},
    error::Error,
    power_supply::PowerSupplyEvents,
};

/// Why the controller looks at the charger again.
#[derive(Clone, Copy)]
enum Trigger {
    /// The HAL started, or the system set a new target.
    Target,
    /// A power supply changed.
    PowerSupply,
}

/// Sets the charger from the target and the battery level.
pub struct Controller {
    charger: Charger,
    /// The latest target. `None` means normal charging.
    targets: watch::Receiver<Option<BatteryLevel>>,
}

impl Controller {
    pub fn new(charger: Charger, targets: watch::Receiver<Option<BatteryLevel>>) -> Self {
        Self { charger, targets }
    }

    /// Runs until the uevents stop.
    pub async fn run(mut self, power_supply: PowerSupplyEvents) -> Result<Infallible, Error> {
        let mut trigger = Trigger::Target;
        loop {
            self.apply(trigger);
            trigger = tokio::select! {
                Ok(()) = self.targets.changed() => Trigger::Target,
                changed = power_supply.changed() => changed.map(|()| Trigger::PowerSupply)?,
            };
        }
    }

    fn apply(&mut self, trigger: Trigger) {
        let target = *self.targets.borrow_and_update();
        let mode = match (target, trigger) {
            (None, Trigger::Target) => ChargeMode::Charge,
            // Without a limit, the switches belong to the vendor charge service.
            (None, Trigger::PowerSupply) => return,
            // A new target is judged from the battery level alone, so a raised target charges at
            // once instead of waiting for the recharge margin of the old one.
            (Some(target), Trigger::Target) => {
                let Some(level) = read_level() else { return };
                ChargeMode::toward(target, level, ChargeMode::Charge)
            }
            (Some(target), Trigger::PowerSupply) => {
                let Some(level) = read_level() else { return };
                let current = match self.charger.mode() {
                    Ok(current) => current,
                    Err(error) => {
                        error!("Cannot read the charger, leaving it: {}", error.describe());
                        return;
                    }
                };
                ChargeMode::toward(target, level, current)
            }
        };
        if let Err(error) = self.charger.set(mode) {
            // The next power supply uevent calls `apply` again.
            error!("Cannot set the charger to {mode:?}: {}", error.describe());
        }
    }
}

/// Reads the battery level, or logs why it cannot be read.
fn read_level() -> Option<BatteryLevel> {
    BatteryLevel::read()
        .inspect_err(|error| {
            error!("Cannot read the battery level, leaving the charger: {}", error.describe());
        })
        .ok()
}
