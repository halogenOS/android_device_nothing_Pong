/*
 * SPDX-FileCopyrightText: The halogenOS Project
 * SPDX-License-Identifier: Apache-2.0
 */

#pragma once

#include <android-base/result.h>
#include <android-base/unique_fd.h>

#include <functional>
#include <string>

namespace aidl {
namespace android {
namespace hardware {
namespace biometrics {
namespace fingerprint {

enum class FodWaitOutcome {
    Lit,
    TouchEnded,
    Unavailable,
};

/** What a capture waits for, asked again whenever FodIllumination::wake() is called. */
struct FodWaitCondition {
    std::function<bool()> touchActive;
    std::function<bool()> overlayReady;
};

/**
 * The FOD brightness shown by the panel. The HAL asks for it through `force_fod_ui`. The display
 * driver sets `fod_ui` once a committed frame shows it and notifies the processes that poll it.
 */
class FodIllumination {
  public:
    /** Uses the sysfs directory of the primary DSI display. */
    FodIllumination();
    explicit FodIllumination(const std::string& panelDir);

    void request(bool on) const;

    /** Blocks until the overlay is ready and the panel shows the FOD brightness, or the touch ends. */
    FodWaitOutcome waitUntilLit(const FodWaitCondition& condition) const;

    /** Makes a running waitUntilLit() ask its condition again. */
    void wake() const;

  private:
    ::android::base::Result<bool> isLit() const;
    void drainWake() const;

    ::android::base::unique_fd mForceFodUi;
    ::android::base::unique_fd mFodUi;
    ::android::base::unique_fd mWake;
};

} // namespace fingerprint
} // namespace biometrics
} // namespace hardware
} // namespace android
} // namespace aidl
