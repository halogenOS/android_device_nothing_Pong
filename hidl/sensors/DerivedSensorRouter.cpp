/*
 * SPDX-FileCopyrightText: The halogenOS Project
 * SPDX-License-Identifier: Apache-2.0
 */

#include "DerivedSensorRouter.h"

#include "DerivedSensors.h"

#include <log/log.h>

#include <algorithm>
#include <ranges>

namespace android {
namespace hardware {
namespace sensors {
namespace V2_1 {
namespace implementation {

using ::android::hardware::sensors::V1_0::MetaDataEventType;
using ::android::hardware::sensors::V1_0::Result;
using ::android::hardware::sensors::V1_0::SensorFlagBits;

namespace {

constexpr uint32_t kReportingModeFlags = static_cast<uint32_t>(SensorFlagBits::MASK_REPORTING_MODE);

bool isNonWakeUpSensorOfType(const SensorInfo& sensor, const char* typeAsString) {
    return sensor.typeAsString == typeAsString &&
           (sensor.flags & static_cast<uint32_t>(SensorFlagBits::WAKE_UP)) == 0;
}

bool reportsOnChange(const SensorInfo& sensor) {
    return (sensor.flags & kReportingModeFlags) ==
           static_cast<uint32_t>(SensorFlagBits::ON_CHANGE_MODE);
}

SensorInfo describeDerivedSensor(const SensorInfo& source,
                                 const DerivedSensorDescriptor& descriptor,
                                 ProxySensorHandle handle) {
    return {
            .sensorHandle = static_cast<int32_t>(handle),
            .name = descriptor.name,
            .vendor = source.vendor,
            .version = 1,
            .type = descriptor.type,
            .typeAsString = descriptor.typeAsString,
            .maxRange = source.maxRange,
            .resolution = source.resolution,
            .power = source.power,
            .minDelay = source.minDelay,
            .fifoReservedEventCount = 0,
            .fifoMaxEventCount = source.fifoMaxEventCount,
            .requiredPermission = source.requiredPermission,
            .maxDelay = source.maxDelay,
            .flags = source.flags & kReportingModeFlags,
    };
}

ProxySensorHandle handleOf(const Event& event) {
    return ProxySensorHandle{event.sensorHandle};
}

bool isFlushComplete(const Event& event) {
    return event.sensorType == SensorType::META_DATA &&
           event.u.meta.what == MetaDataEventType::META_DATA_FLUSH_COMPLETE;
}

SensorBatch fastestOf(const SensorBatch& first, const SensorBatch& second) {
    return {
            .samplingPeriodNs = std::min(first.samplingPeriodNs, second.samplingPeriodNs),
            .maxReportLatencyNs = std::min(first.maxReportLatencyNs, second.maxReportLatencyNs),
    };
}

}  // namespace

DerivedSensorRouter::DerivedSensorRouter(const std::map<int32_t, SensorInfo>& sensors,
                                         ProxySensorHandle firstDerivedHandle,
                                         SubHalSensors& subHalSensors)
    : mSubHalSensors(subHalSensors) {
    for (const DerivedSensorDescriptor& descriptor : kDerivedSensors) {
        auto source = std::ranges::find_if(sensors, [&](const auto& entry) {
            return isNonWakeUpSensorOfType(entry.second, descriptor.sourceTypeAsString);
        });
        if (source == sensors.end()) {
            ALOGW("Not listing %s: no non-wakeup %s sensor to derive it from",
                  descriptor.typeAsString, descriptor.sourceTypeAsString);
            continue;
        }

        const SensorInfo& sourceInfo = source->second;
        const ProxySensorHandle sourceHandle{sourceInfo.sensorHandle};
        const ProxySensorHandle derivedHandle{static_cast<int32_t>(firstDerivedHandle) +
                                              static_cast<int32_t>(mDerivedSensors.size())};

        SourceSensor& sourceSensor = mSources.try_emplace(sourceHandle).first->second;
        sourceSensor.handle = sourceHandle;
        sourceSensor.type = sourceInfo.type;
        sourceSensor.derivedSensors.try_emplace(
                derivedHandle, DerivedSensor{
                                       .handle = derivedHandle,
                                       .type = descriptor.type,
                                       .sourceValueIndex = descriptor.sourceValueIndex,
                                       .unmeasuredSourceValue = descriptor.unmeasuredSourceValue,
                                       .reportsOnChange = reportsOnChange(sourceInfo),
                               });
        sourceSensor.requestState.requests.try_emplace(sourceHandle);
        sourceSensor.requestState.requests.try_emplace(derivedHandle);
        mSourceHandleByRoutedHandle.try_emplace(sourceHandle, sourceHandle);
        mSourceHandleByRoutedHandle.try_emplace(derivedHandle, sourceHandle);

        mDerivedSensors.push_back(describeDerivedSensor(sourceInfo, descriptor, derivedHandle));
    }
}

Result DerivedSensorRouter::activate(ProxySensorHandle sensorHandle, bool enabled) {
    SourceSensor* source = findSourceOf(sensorHandle);
    if (source == nullptr) {
        return mSubHalSensors.activate(sensorHandle, enabled);
    }
    return updateRequest(*source, sensorHandle,
                         [&](SensorRequest& request) { request.enabled = enabled; });
}

Result DerivedSensorRouter::batch(ProxySensorHandle sensorHandle, SensorBatch batch) {
    SourceSensor* source = findSourceOf(sensorHandle);
    if (source == nullptr) {
        return mSubHalSensors.batch(sensorHandle, batch);
    }
    return updateRequest(*source, sensorHandle,
                         [&](SensorRequest& request) { request.batch = batch; });
}

Result DerivedSensorRouter::flush(ProxySensorHandle sensorHandle) {
    SourceSensor* source = findSourceOf(sensorHandle);
    if (source == nullptr) {
        return mSubHalSensors.flush(sensorHandle);
    }

    std::lock_guard<std::mutex> requestLock(mRequestMutex);
    if (!source->requestState.requests.at(sensorHandle).enabled) {
        return Result::BAD_VALUE;
    }
    {
        std::lock_guard<std::mutex> routingLock(mRoutingMutex);
        source->routingState.pendingFlushCompletes.push_back(sensorHandle);
    }
    Result result = mSubHalSensors.flush(source->handle);
    if (result != Result::OK) {
        withdrawFlushComplete(*source, sensorHandle);
    }
    return result;
}

void DerivedSensorRouter::routeEvents(const std::vector<Event>& events,
                                      const PostEvents& postEvents) {
    if (std::ranges::none_of(
                events, [&](const Event& event) { return mSources.contains(handleOf(event)); })) {
        postEvents(events);
        return;
    }

    std::vector<Event> routedEvents;
    routedEvents.reserve(events.size());
    std::lock_guard<std::mutex> routingLock(mRoutingMutex);
    for (const Event& event : events) {
        auto source = mSources.find(handleOf(event));
        if (source == mSources.end()) {
            routedEvents.push_back(event);
        } else {
            routeSourceEvent(source->second, event, routedEvents);
        }
    }
    postEvents(routedEvents);
}

DerivedSensorRouter::SourceSensor* DerivedSensorRouter::findSourceOf(
        ProxySensorHandle sensorHandle) {
    auto sourceHandle = mSourceHandleByRoutedHandle.find(sensorHandle);
    if (sourceHandle == mSourceHandleByRoutedHandle.end()) {
        return nullptr;
    }
    return &mSources.at(sourceHandle->second);
}

Result DerivedSensorRouter::updateRequest(SourceSensor& source, ProxySensorHandle sensorHandle,
                                          const std::function<void(SensorRequest&)>& update) {
    std::lock_guard<std::mutex> requestLock(mRequestMutex);
    std::map<ProxySensorHandle, SensorRequest> requests = source.requestState.requests;
    update(requests.at(sensorHandle));

    SourceState target = combineRequests(requests);
    if (Result result = changeSourceState(source, target); result != Result::OK) {
        return result;
    }

    bool wasEnabled = source.requestState.requests.at(sensorHandle).enabled;
    bool enabled = requests.at(sensorHandle).enabled;
    source.requestState = {.requests = std::move(requests), .state = target};
    if (enabled && !wasEnabled) {
        startRouting(source, sensorHandle);
    } else if (!enabled && wasEnabled) {
        stopRouting(source, sensorHandle);
    }
    return Result::OK;
}

Result DerivedSensorRouter::changeSourceState(SourceSensor& source, const SourceState& target) {
    const SourceState& current = source.requestState.state;
    if (target == current) {
        return Result::OK;
    }

    if (!target) {
        Result result = mSubHalSensors.activate(source.handle, false);
        if (result == Result::OK) {
            forgetSourceEvents(source);
        }
        return result;
    }

    if (target->batch && (!current || current->batch != target->batch)) {
        if (Result result = mSubHalSensors.batch(source.handle, *target->batch);
            result != Result::OK) {
            return result;
        }
    }
    if (current) {
        return Result::OK;
    }
    forgetSourceEvents(source);
    return mSubHalSensors.activate(source.handle, true);
}

DerivedSensorRouter::SourceState DerivedSensorRouter::combineRequests(
        const std::map<ProxySensorHandle, SensorRequest>& requests) {
    SourceState combined;
    for (const SensorRequest& request : std::views::values(requests)) {
        if (!request.enabled) {
            continue;
        }
        if (!combined) {
            combined.emplace();
        }
        if (request.batch) {
            combined->batch =
                    combined->batch ? fastestOf(*combined->batch, *request.batch) : *request.batch;
        }
    }
    return combined;
}

void DerivedSensorRouter::forgetSourceEvents(SourceSensor& source) {
    std::lock_guard<std::mutex> routingLock(mRoutingMutex);
    source.routingState.pendingFlushCompletes.clear();
    source.routingState.latestDataEvent.reset();
}

void DerivedSensorRouter::startRouting(SourceSensor& source, ProxySensorHandle sensorHandle) {
    std::lock_guard<std::mutex> routingLock(mRoutingMutex);
    RoutingState& routing = source.routingState;
    routing.enabledHandles.insert(sensorHandle);
    if (!routing.latestDataEvent) {
        return;
    }
    std::vector<Event> firstEvents;
    appendDataEvent(source, sensorHandle, *routing.latestDataEvent, firstEvents);
    mSubHalSensors.postEventsToFramework(firstEvents);
}

void DerivedSensorRouter::stopRouting(SourceSensor& source, ProxySensorHandle sensorHandle) {
    std::lock_guard<std::mutex> routingLock(mRoutingMutex);
    RoutingState& routing = source.routingState;
    routing.enabledHandles.erase(sensorHandle);
    routing.lastDerivedValues.erase(sensorHandle);
    std::ranges::replace(routing.pendingFlushCompletes, std::optional(sensorHandle), std::nullopt);
}

void DerivedSensorRouter::withdrawFlushComplete(SourceSensor& source,
                                                ProxySensorHandle sensorHandle) {
    std::lock_guard<std::mutex> routingLock(mRoutingMutex);
    std::deque<std::optional<ProxySensorHandle>>& pending =
            source.routingState.pendingFlushCompletes;
    auto latest = std::find(pending.rbegin(), pending.rend(), std::optional(sensorHandle));
    if (latest != pending.rend()) {
        pending.erase(std::next(latest).base());
    }
}

void DerivedSensorRouter::routeSourceEvent(SourceSensor& source, const Event& event,
                                           std::vector<Event>& routedEvents) {
    RoutingState& routing = source.routingState;
    if (isFlushComplete(event) && !routing.pendingFlushCompletes.empty()) {
        std::optional<ProxySensorHandle> requester = routing.pendingFlushCompletes.front();
        routing.pendingFlushCompletes.pop_front();
        if (requester) {
            Event flushComplete = event;
            flushComplete.sensorHandle = static_cast<int32_t>(*requester);
            routedEvents.push_back(flushComplete);
        }
    } else if (event.sensorType == source.type) {
        routing.latestDataEvent = event;
        for (ProxySensorHandle receiver : routing.enabledHandles) {
            appendDataEvent(source, receiver, event, routedEvents);
        }
    } else {
        routedEvents.push_back(event);
    }
}

void DerivedSensorRouter::appendDataEvent(SourceSensor& source, ProxySensorHandle receiver,
                                          const Event& sourceEvent,
                                          std::vector<Event>& routedEvents) {
    if (receiver == source.handle) {
        routedEvents.push_back(sourceEvent);
        return;
    }

    const DerivedSensor& derived = source.derivedSensors.at(receiver);
    float value = sourceEvent.u.data[derived.sourceValueIndex];
    if (derived.unmeasuredSourceValue == value) {
        return;
    }
    auto [lastValue, isFirstEvent] =
            source.routingState.lastDerivedValues.try_emplace(receiver, value);
    if (!isFirstEvent) {
        if (derived.reportsOnChange && lastValue->second == value) {
            return;
        }
        lastValue->second = value;
    }
    routedEvents.push_back(derived.deriveEvent(sourceEvent));
}

Event DerivedSensorRouter::DerivedSensor::deriveEvent(const Event& sourceEvent) const {
    Event event{
            .timestamp = sourceEvent.timestamp,
            .sensorHandle = static_cast<int32_t>(handle),
            .sensorType = type,
            .u = {},
    };
    event.u.data = {};
    event.u.data[0] = sourceEvent.u.data[sourceValueIndex];
    return event;
}

}  // namespace implementation
}  // namespace V2_1
}  // namespace sensors
}  // namespace hardware
}  // namespace android
