/*
 * SPDX-FileCopyrightText: The halogenOS Project
 * SPDX-License-Identifier: Apache-2.0
 */

#include "DerivedSensorRouter.h"

#include "DerivedSensors.h"

#include <gtest/gtest.h>

#include <variant>

namespace android {
namespace hardware {
namespace sensors {
namespace V2_1 {
namespace implementation {
namespace {

using ::android::hardware::sensors::V1_0::MetaDataEventType;
using ::android::hardware::sensors::V1_0::Result;
using ::android::hardware::sensors::V1_0::SensorFlagBits;

constexpr ProxySensorHandle kSourceHandle{0x3f3};
constexpr ProxySensorHandle kDerivedHandle{0x02000000};
constexpr ProxySensorHandle kOtherHandle{0x0b};
constexpr SensorType kSourceType = static_cast<SensorType>(33171001);
constexpr SensorBatch kSlowBatch{.samplingPeriodNs = 250'000'000, .maxReportLatencyNs = 0};
constexpr SensorBatch kFastBatch{.samplingPeriodNs = 100'000'000, .maxReportLatencyNs = 0};
constexpr float kFlushComplete = -1;

struct ActivateCall {
    ProxySensorHandle sensorHandle;
    bool enabled;

    bool operator==(const ActivateCall&) const = default;
};

struct BatchCall {
    ProxySensorHandle sensorHandle;
    SensorBatch batch;

    bool operator==(const BatchCall&) const = default;
};

struct FlushCall {
    ProxySensorHandle sensorHandle;

    bool operator==(const FlushCall&) const = default;
};

using SubHalCall = std::variant<ActivateCall, BatchCall, FlushCall>;

class FakeSubHalSensors : public SubHalSensors {
  public:
    Result activate(ProxySensorHandle sensorHandle, bool enabled) override {
        calls.push_back(ActivateCall{sensorHandle, enabled});
        return result;
    }

    Result batch(ProxySensorHandle sensorHandle, SensorBatch batch) override {
        calls.push_back(BatchCall{sensorHandle, batch});
        return result;
    }

    Result flush(ProxySensorHandle sensorHandle) override {
        calls.push_back(FlushCall{sensorHandle});
        return result;
    }

    void postEventsToFramework(const std::vector<Event>& events) override {
        frameworkEvents.insert(frameworkEvents.end(), events.begin(), events.end());
    }

    Result result = Result::OK;
    std::vector<SubHalCall> calls;
    std::vector<Event> frameworkEvents;
};

SensorInfo describeSensor(ProxySensorHandle handle, SensorType type, const char* typeAsString,
                          uint32_t flags) {
    SensorInfo sensor{};
    sensor.sensorHandle = static_cast<int32_t>(handle);
    sensor.type = type;
    sensor.typeAsString = typeAsString;
    sensor.flags = flags;
    return sensor;
}

std::map<int32_t, SensorInfo> listSensors(std::initializer_list<SensorInfo> sensors) {
    std::map<int32_t, SensorInfo> sensorsByHandle;
    for (const SensorInfo& sensor : sensors) {
        sensorsByHandle.emplace(sensor.sensorHandle, sensor);
    }
    return sensorsByHandle;
}

const SensorInfo kOnChangeSource =
        describeSensor(kSourceHandle, kSourceType, kDerivedSensors.front().sourceTypeAsString,
                       static_cast<uint32_t>(SensorFlagBits::ON_CHANGE_MODE));

const SensorInfo kOtherSensor =
        describeSensor(kOtherHandle, SensorType::ACCELEROMETER, "android.sensor.accelerometer",
                       static_cast<uint32_t>(SensorFlagBits::CONTINUOUS_MODE));

Event colorEvent(int64_t timestamp, float colorTemperature) {
    Event event{.timestamp = timestamp,
                .sensorHandle = static_cast<int32_t>(kSourceHandle),
                .sensorType = kSourceType,
                .u = {}};
    event.u.data = {};
    event.u.data[kDerivedSensors.front().sourceValueIndex] = colorTemperature;
    return event;
}

Event flushCompleteEvent() {
    Event event{.timestamp = 0,
                .sensorHandle = static_cast<int32_t>(kSourceHandle),
                .sensorType = SensorType::META_DATA,
                .u = {}};
    event.u.meta.what = MetaDataEventType::META_DATA_FLUSH_COMPLETE;
    return event;
}

Event otherEvent() {
    Event event{.timestamp = 1,
                .sensorHandle = static_cast<int32_t>(kOtherHandle),
                .sensorType = SensorType::ACCELEROMETER,
                .u = {}};
    event.u.data = {};
    return event;
}

struct ReceivedEvent {
    ProxySensorHandle sensorHandle;
    float firstValue;

    bool operator==(const ReceivedEvent&) const = default;
};

bool isFlushCompleteEvent(const Event& event) {
    return event.sensorType == SensorType::META_DATA &&
           event.u.meta.what == MetaDataEventType::META_DATA_FLUSH_COMPLETE;
}

std::vector<ReceivedEvent> summarize(const std::vector<Event>& events) {
    std::vector<ReceivedEvent> summary;
    for (const Event& event : events) {
        summary.push_back({ProxySensorHandle{event.sensorHandle},
                           isFlushCompleteEvent(event) ? kFlushComplete : event.u.data[0]});
    }
    return summary;
}

class DerivedSensorRouterTest : public ::testing::Test {
  protected:
    std::vector<ReceivedEvent> route(const std::vector<Event>& events) {
        std::vector<Event> posted;
        router.routeEvents(events, [&](const std::vector<Event>& routedEvents) {
            posted.insert(posted.end(), routedEvents.begin(), routedEvents.end());
        });
        return summarize(posted);
    }

    FakeSubHalSensors subHal;
    DerivedSensorRouter router{listSensors({kOnChangeSource, kOtherSensor}), kDerivedHandle,
                               subHal};
};

TEST_F(DerivedSensorRouterTest, ListsDerivedSensorAtFirstDerivedHandle) {
    ASSERT_EQ(router.derivedSensors().size(), 1u);
    const SensorInfo& derived = router.derivedSensors().front();
    EXPECT_EQ(derived.sensorHandle, static_cast<int32_t>(kDerivedHandle));
    EXPECT_EQ(derived.type, kDerivedSensors.front().type);
    EXPECT_EQ(derived.typeAsString, kDerivedSensors.front().typeAsString);
    EXPECT_EQ(derived.flags, kOnChangeSource.flags);
}

TEST(DerivedSensorRouterSourceTest, ListsNothingWithoutNonWakeUpSource) {
    FakeSubHalSensors subHal;
    SensorInfo wakeUpSource = kOnChangeSource;
    wakeUpSource.flags |= static_cast<uint32_t>(SensorFlagBits::WAKE_UP);
    DerivedSensorRouter router{listSensors({wakeUpSource}), kDerivedHandle, subHal};
    EXPECT_TRUE(router.derivedSensors().empty());
}

TEST_F(DerivedSensorRouterTest, ForwardsOtherSensorsUnchanged) {
    EXPECT_EQ(router.batch(kOtherHandle, kSlowBatch), Result::OK);
    EXPECT_EQ(router.activate(kOtherHandle, true), Result::OK);
    EXPECT_EQ(router.flush(kOtherHandle), Result::OK);
    EXPECT_EQ(subHal.calls,
              (std::vector<SubHalCall>{BatchCall{kOtherHandle, kSlowBatch},
                                       ActivateCall{kOtherHandle, true}, FlushCall{kOtherHandle}}));
}

TEST_F(DerivedSensorRouterTest, PassesBatchesWithoutSourceEventsThroughUncopied) {
    const std::vector<Event> events{otherEvent()};
    const std::vector<Event>* posted = nullptr;
    router.routeEvents(events,
                       [&](const std::vector<Event>& routedEvents) { posted = &routedEvents; });
    EXPECT_EQ(posted, &events);
}

TEST_F(DerivedSensorRouterTest, RunsSourceAtFastestRequestUntilBothAreOff) {
    router.batch(kDerivedHandle, kSlowBatch);
    router.activate(kDerivedHandle, true);
    router.batch(kSourceHandle, kFastBatch);
    router.activate(kSourceHandle, true);
    router.activate(kSourceHandle, false);
    router.activate(kDerivedHandle, false);
    EXPECT_EQ(subHal.calls, (std::vector<SubHalCall>{
                                    BatchCall{kSourceHandle, kSlowBatch},
                                    ActivateCall{kSourceHandle, true},
                                    BatchCall{kSourceHandle, kFastBatch},
                                    BatchCall{kSourceHandle, kSlowBatch},
                                    ActivateCall{kSourceHandle, false},
                            }));
}

TEST_F(DerivedSensorRouterTest, LeavesSourceAloneWhileItsStateDoesNotChange) {
    router.batch(kDerivedHandle, kSlowBatch);
    router.activate(kSourceHandle, false);
    EXPECT_TRUE(subHal.calls.empty());
}

TEST_F(DerivedSensorRouterTest, KeepsHandleOffWhenSubHalRefusesActivation) {
    subHal.result = Result::BAD_VALUE;
    EXPECT_EQ(router.activate(kDerivedHandle, true), Result::BAD_VALUE);
    subHal.result = Result::OK;
    EXPECT_EQ(route({colorEvent(1, 5222)}), std::vector<ReceivedEvent>{});
    EXPECT_EQ(router.flush(kDerivedHandle), Result::BAD_VALUE);
}

TEST_F(DerivedSensorRouterTest, PassesSourceEventsOnlyWhileSourceIsEnabled) {
    router.activate(kDerivedHandle, true);
    EXPECT_EQ(route({colorEvent(1, 5222)}), (std::vector<ReceivedEvent>{{kDerivedHandle, 5222}}));
    router.activate(kSourceHandle, true);
    EXPECT_EQ(route({colorEvent(2, 3350)}),
              (std::vector<ReceivedEvent>{{kSourceHandle, 0}, {kDerivedHandle, 3350}}));
}

TEST_F(DerivedSensorRouterTest, ReportsOnlyChangesOfDerivedValue) {
    router.activate(kDerivedHandle, true);
    EXPECT_EQ(route({colorEvent(1, 5222), colorEvent(2, 5222), colorEvent(3, 5300)}),
              (std::vector<ReceivedEvent>{{kDerivedHandle, 5222}, {kDerivedHandle, 5300}}));
}

TEST_F(DerivedSensorRouterTest, ReportsNothingWhileSourceCannotMeasure) {
    router.activate(kDerivedHandle, true);
    const float unmeasured = *kDerivedSensors.front().unmeasuredSourceValue;
    EXPECT_EQ(route({colorEvent(1, unmeasured), colorEvent(2, 5222), colorEvent(3, unmeasured),
                     colorEvent(4, 5222)}),
              (std::vector<ReceivedEvent>{{kDerivedHandle, 5222}}));
}

TEST_F(DerivedSensorRouterTest, SendsNoUnmeasuredValueAsFirstEvent) {
    router.activate(kSourceHandle, true);
    route({colorEvent(1, *kDerivedSensors.front().unmeasuredSourceValue)});
    router.activate(kDerivedHandle, true);
    EXPECT_TRUE(subHal.frameworkEvents.empty());
}

TEST_F(DerivedSensorRouterTest, SendsLatestValueAsFirstEventToNewlyEnabledHandle) {
    router.activate(kSourceHandle, true);
    route({colorEvent(1, 5222)});
    router.activate(kDerivedHandle, true);
    EXPECT_EQ(summarize(subHal.frameworkEvents),
              (std::vector<ReceivedEvent>{{kDerivedHandle, 5222}}));
    EXPECT_EQ(route({colorEvent(2, 5222)}), (std::vector<ReceivedEvent>{{kSourceHandle, 0}}));
}

TEST_F(DerivedSensorRouterTest, SendsNoFirstEventFromBeforeSourceWasOff) {
    router.activate(kSourceHandle, true);
    route({colorEvent(1, 5222)});
    router.activate(kSourceHandle, false);
    router.activate(kDerivedHandle, true);
    EXPECT_TRUE(subHal.frameworkEvents.empty());
}

TEST_F(DerivedSensorRouterTest, ReturnsFlushCompleteToHandleThatAskedForIt) {
    router.activate(kSourceHandle, true);
    router.activate(kDerivedHandle, true);
    EXPECT_EQ(router.flush(kDerivedHandle), Result::OK);
    EXPECT_EQ(router.flush(kSourceHandle), Result::OK);
    EXPECT_EQ(subHal.calls.back(), SubHalCall{FlushCall{kSourceHandle}});
    EXPECT_EQ(route({flushCompleteEvent(), flushCompleteEvent()}),
              (std::vector<ReceivedEvent>{{kDerivedHandle, kFlushComplete},
                                          {kSourceHandle, kFlushComplete}}));
}

TEST_F(DerivedSensorRouterTest, RefusesFlushOfInactiveHandle) {
    router.activate(kSourceHandle, true);
    subHal.calls.clear();
    EXPECT_EQ(router.flush(kDerivedHandle), Result::BAD_VALUE);
    EXPECT_TRUE(subHal.calls.empty());
}

TEST_F(DerivedSensorRouterTest, ForgetsFailedFlush) {
    router.activate(kSourceHandle, true);
    router.activate(kDerivedHandle, true);
    subHal.result = Result::BAD_VALUE;
    EXPECT_EQ(router.flush(kDerivedHandle), Result::BAD_VALUE);
    subHal.result = Result::OK;
    router.flush(kSourceHandle);
    EXPECT_EQ(route({flushCompleteEvent()}),
              (std::vector<ReceivedEvent>{{kSourceHandle, kFlushComplete}}));
}

TEST_F(DerivedSensorRouterTest, DropsFlushCompleteOfHandleDisabledMeanwhile) {
    router.activate(kSourceHandle, true);
    router.activate(kDerivedHandle, true);
    router.flush(kDerivedHandle);
    router.flush(kSourceHandle);
    router.activate(kDerivedHandle, false);
    EXPECT_EQ(route({flushCompleteEvent(), flushCompleteEvent()}),
              (std::vector<ReceivedEvent>{{kSourceHandle, kFlushComplete}}));
}

TEST_F(DerivedSensorRouterTest, ForgetsPendingFlushesWhenSourceTurnsOff) {
    router.activate(kDerivedHandle, true);
    router.flush(kDerivedHandle);
    router.activate(kDerivedHandle, false);
    router.activate(kSourceHandle, true);
    router.flush(kSourceHandle);
    EXPECT_EQ(route({flushCompleteEvent()}),
              (std::vector<ReceivedEvent>{{kSourceHandle, kFlushComplete}}));
}

}  // namespace
}  // namespace implementation
}  // namespace V2_1
}  // namespace sensors
}  // namespace hardware
}  // namespace android
