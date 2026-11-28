/*
 * SPDX-FileCopyrightText: The halogenOS Project
 * SPDX-License-Identifier: Apache-2.0
 */

#pragma once

#include <android/hardware/sensors/2.1/types.h>

#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <optional>

namespace android {
namespace hardware {
namespace sensors {
namespace V2_1 {
namespace implementation {

struct DerivedSensorDescriptor {
    const char* sourceTypeAsString;
    size_t sourceValueIndex;
    // The value the source reports at the index while it cannot measure, which the derived sensor
    // does not report.
    std::optional<float> unmeasuredSourceValue;
    const char* name;
    SensorType type;
    const char* typeAsString;
};

inline constexpr size_t kRgbSensorColorTemperatureValueIndex = 4;

// The color temperature the front RGB sensor of Pong reports in light too dim to measure, and as
// its first value after it turns on. Read from the sensor events on the device.
inline constexpr float kRgbSensorUnmeasuredColorTemperature = 4997.2017f;

inline constexpr SensorType kAmbientColorTemperatureSensorType =
        static_cast<SensorType>(static_cast<int32_t>(SensorType::DEVICE_PRIVATE_BASE) + 0x100);

inline constexpr std::array kDerivedSensors{
        DerivedSensorDescriptor{
                .sourceTypeAsString = "qti.sensor.rgb",
                .sourceValueIndex = kRgbSensorColorTemperatureValueIndex,
                .unmeasuredSourceValue = kRgbSensorUnmeasuredColorTemperature,
                .name = "Ambient Color Temperature",
                .type = kAmbientColorTemperatureSensorType,
                .typeAsString = "custom.sensor.ambient_color_temperature",
        },
};

static_assert(std::ranges::all_of(kDerivedSensors, [](const DerivedSensorDescriptor& descriptor) {
    return descriptor.sourceValueIndex < decltype(V1_0::EventPayload::data)::size();
}));

static_assert(std::ranges::all_of(kDerivedSensors, [](const DerivedSensorDescriptor& descriptor) {
    return static_cast<int32_t>(descriptor.type) >=
           static_cast<int32_t>(SensorType::DEVICE_PRIVATE_BASE);
}));

}  // namespace implementation
}  // namespace V2_1
}  // namespace sensors
}  // namespace hardware
}  // namespace android
