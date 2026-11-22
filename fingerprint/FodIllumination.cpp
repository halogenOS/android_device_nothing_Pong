/*
 * SPDX-FileCopyrightText: The halogenOS Project
 * SPDX-License-Identifier: Apache-2.0
 */

#define LOG_TAG "FodIllumination"

#include "FodIllumination.h"

#include <fcntl.h>
#include <poll.h>
#include <sys/eventfd.h>
#include <unistd.h>

#include <log/log.h>

#include <array>
#include <cstring>
#include <string>

namespace aidl {
namespace android {
namespace hardware {
namespace biometrics {
namespace fingerprint {

namespace {

constexpr const char* kPanelDir = "/sys/devices/platform/soc/soc:qcom,dsi-display-primary";

::android::base::unique_fd openPanelNode(const std::string& panelDir, const char* node, int flags) {
    const std::string path = panelDir + "/" + node;
    ::android::base::unique_fd fd(open(path.c_str(), flags | O_CLOEXEC));
    if (fd < 0) ALOGE("failed to open %s: %s", path.c_str(), strerror(errno));
    return fd;
}

} // namespace

FodIllumination::FodIllumination() : FodIllumination(kPanelDir) {}

FodIllumination::FodIllumination(const std::string& panelDir)
    : mForceFodUi(openPanelNode(panelDir, "force_fod_ui", O_WRONLY)),
      mFodUi(openPanelNode(panelDir, "fod_ui", O_RDONLY)),
      mWake(eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC)) {
    if (mWake < 0) ALOGE("failed to create the wake eventfd: %s", strerror(errno));
}

void FodIllumination::request(bool on) const {
    const char state = on ? '1' : '0';
    if (TEMP_FAILURE_RETRY(pwrite(mForceFodUi, &state, sizeof(state), 0)) != sizeof(state)) {
        ALOGE("failed to write force_fod_ui: %s", strerror(errno));
    }
}

::android::base::Result<bool> FodIllumination::isLit() const {
    char state;
    if (TEMP_FAILURE_RETRY(pread(mFodUi, &state, sizeof(state), 0)) != sizeof(state)) {
        return ::android::base::ErrnoError() << "failed to read fod_ui";
    }
    return state != '0';
}

FodWaitOutcome FodIllumination::waitUntilLit(const FodWaitCondition& condition) const {
    while (true) {
        if (!condition.touchActive()) return FodWaitOutcome::TouchEnded;

        const auto lit = isLit();
        if (!lit.ok()) {
            ALOGE("%s", lit.error().message().c_str());
            return FodWaitOutcome::Unavailable;
        }
        if (*lit && condition.overlayReady()) return FodWaitOutcome::Lit;

        std::array<pollfd, 2> polls{{
                {.fd = mFodUi.get(), .events = POLLPRI | POLLERR},
                {.fd = mWake.get(), .events = POLLIN},
        }};
        if (TEMP_FAILURE_RETRY(poll(polls.data(), polls.size(), -1)) < 0) {
            ALOGE("failed to poll fod_ui: %s", strerror(errno));
            return FodWaitOutcome::Unavailable;
        }
        if (polls[1].revents & POLLIN) drainWake();
    }
}

void FodIllumination::wake() const {
    if (eventfd_write(mWake, 1) < 0) ALOGE("failed to wake the wait: %s", strerror(errno));
}

void FodIllumination::drainWake() const {
    eventfd_t pending;
    if (eventfd_read(mWake, &pending) < 0 && errno != EAGAIN) {
        ALOGE("failed to drain the wake eventfd: %s", strerror(errno));
    }
}

} // namespace fingerprint
} // namespace biometrics
} // namespace hardware
} // namespace android
} // namespace aidl
