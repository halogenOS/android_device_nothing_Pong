/*
 * SPDX-FileCopyrightText: The halogenOS Project
 * SPDX-License-Identifier: Apache-2.0
 */

#pragma once

#include <android/hardware/sensors/2.1/types.h>

#include <deque>
#include <functional>
#include <map>
#include <mutex>
#include <optional>
#include <set>
#include <vector>

namespace android {
namespace hardware {
namespace sensors {
namespace V2_1 {
namespace implementation {

enum class ProxySensorHandle : int32_t {};

struct SensorBatch {
    int64_t samplingPeriodNs;
    int64_t maxReportLatencyNs;

    bool operator==(const SensorBatch&) const = default;
};

class SubHalSensors {
  public:
    virtual ~SubHalSensors() = default;

    virtual V1_0::Result activate(ProxySensorHandle sensorHandle, bool enabled) = 0;

    virtual V1_0::Result batch(ProxySensorHandle sensorHandle, SensorBatch batch) = 0;

    virtual V1_0::Result flush(ProxySensorHandle sensorHandle) = 0;

    virtual void postEventsToFramework(const std::vector<Event>& events) = 0;
};

class DerivedSensorRouter {
  public:
    using PostEvents = std::function<void(const std::vector<Event>&)>;

    DerivedSensorRouter(const std::map<int32_t, SensorInfo>& sensors,
                        ProxySensorHandle firstDerivedHandle, SubHalSensors& subHalSensors);

    const std::vector<SensorInfo>& derivedSensors() const { return mDerivedSensors; }

    V1_0::Result activate(ProxySensorHandle sensorHandle, bool enabled);

    V1_0::Result batch(ProxySensorHandle sensorHandle, SensorBatch batch);

    V1_0::Result flush(ProxySensorHandle sensorHandle);

    void routeEvents(const std::vector<Event>& events, const PostEvents& postEvents);

  private:
    struct SensorRequest {
        bool enabled = false;
        std::optional<SensorBatch> batch;
    };

    struct RunningSource {
        std::optional<SensorBatch> batch;

        bool operator==(const RunningSource&) const = default;
    };

    using SourceState = std::optional<RunningSource>;

    struct RequestState {
        std::map<ProxySensorHandle, SensorRequest> requests;
        SourceState state;
    };

    struct RoutingState {
        std::set<ProxySensorHandle> enabledHandles;
        std::deque<std::optional<ProxySensorHandle>> pendingFlushCompletes;
        std::optional<Event> latestDataEvent;
        std::map<ProxySensorHandle, float> lastDerivedValues;
    };

    struct DerivedSensor {
        ProxySensorHandle handle;
        SensorType type;
        size_t sourceValueIndex;
        std::optional<float> unmeasuredSourceValue;
        bool reportsOnChange;

        Event deriveEvent(const Event& sourceEvent) const;
    };

    struct SourceSensor {
        ProxySensorHandle handle;
        SensorType type;
        std::map<ProxySensorHandle, DerivedSensor> derivedSensors;
        RequestState requestState;
        RoutingState routingState;
    };

    SourceSensor* findSourceOf(ProxySensorHandle sensorHandle);

    V1_0::Result updateRequest(SourceSensor& source, ProxySensorHandle sensorHandle,
                               const std::function<void(SensorRequest&)>& update);

    static SourceState combineRequests(const std::map<ProxySensorHandle, SensorRequest>& requests);

    V1_0::Result changeSourceState(SourceSensor& source, const SourceState& target);

    void forgetSourceEvents(SourceSensor& source);

    void startRouting(SourceSensor& source, ProxySensorHandle sensorHandle);

    void stopRouting(SourceSensor& source, ProxySensorHandle sensorHandle);

    void withdrawFlushComplete(SourceSensor& source, ProxySensorHandle sensorHandle);

    static void routeSourceEvent(SourceSensor& source, const Event& event,
                                 std::vector<Event>& routedEvents);

    static void appendDataEvent(SourceSensor& source, ProxySensorHandle receiver,
                                const Event& sourceEvent, std::vector<Event>& routedEvents);

    SubHalSensors& mSubHalSensors;

    std::vector<SensorInfo> mDerivedSensors;

    std::map<ProxySensorHandle, SourceSensor> mSources;

    std::map<ProxySensorHandle, ProxySensorHandle> mSourceHandleByRoutedHandle;

    std::mutex mRequestMutex;

    std::mutex mRoutingMutex;
};

}  // namespace implementation
}  // namespace V2_1
}  // namespace sensors
}  // namespace hardware
}  // namespace android
