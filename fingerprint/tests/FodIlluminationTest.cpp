/*
 * SPDX-FileCopyrightText: The halogenOS Project
 * SPDX-License-Identifier: Apache-2.0
 */

#include "FodIllumination.h"

#include <android-base/file.h>
#include <gtest/gtest.h>

#include <atomic>
#include <future>
#include <string>

using ::android::base::ReadFileToString;
using ::android::base::WriteStringToFile;

namespace aidl {
namespace android {
namespace hardware {
namespace biometrics {
namespace fingerprint {

namespace {

class FodIlluminationTest : public ::testing::Test {
  protected:
    void SetUp() override {
        writeNode("fod_ui", "0");
        writeNode("force_fod_ui", "0");
    }

    std::string nodePath(const char* node) const { return std::string(mPanelDir.path) + "/" + node; }

    void writeNode(const char* node, const char* value) const {
        ASSERT_TRUE(WriteStringToFile(value, nodePath(node)));
    }

    std::string readNode(const char* node) const {
        std::string value;
        EXPECT_TRUE(ReadFileToString(nodePath(node), &value));
        return value;
    }

    TemporaryDir mPanelDir;
};

// A request for the FOD brightness is written to force_fod_ui as 1, and its withdrawal as 0.
TEST_F(FodIlluminationTest, RequestWritesForceFodUi) {
    const FodIllumination illumination(mPanelDir.path);

    illumination.request(true);
    EXPECT_EQ(readNode("force_fod_ui"), "1");

    illumination.request(false);
    EXPECT_EQ(readNode("force_fod_ui"), "0");
}

// The capture may start once the overlay is ready and fod_ui reads 1.
TEST_F(FodIlluminationTest, LitPanelWithReadyOverlayIsLit) {
    writeNode("fod_ui", "1");
    const FodIllumination illumination(mPanelDir.path);

    EXPECT_EQ(illumination.waitUntilLit({
                      .touchActive = [] { return true; },
                      .overlayReady = [] { return true; },
              }),
              FodWaitOutcome::Lit);
}

// A touch that has ended never starts a capture, even on a lit panel.
TEST_F(FodIlluminationTest, EndedTouchEndsTheWaitOnALitPanel) {
    writeNode("fod_ui", "1");
    const FodIllumination illumination(mPanelDir.path);

    EXPECT_EQ(illumination.waitUntilLit({
                      .touchActive = [] { return false; },
                      .overlayReady = [] { return true; },
              }),
              FodWaitOutcome::TouchEnded);
}

// On a lit panel the wait goes on until the overlay is ready and wake() asks again.
TEST_F(FodIlluminationTest, LitPanelWaitsForTheOverlay) {
    writeNode("fod_ui", "1");
    const FodIllumination illumination(mPanelDir.path);
    std::atomic<bool> overlayReady = false;

    auto outcome = std::async(std::launch::async, [&] {
        return illumination.waitUntilLit({
                .touchActive = [] { return true; },
                .overlayReady = [&] { return overlayReady.load(); },
        });
    });
    overlayReady = true;
    illumination.wake();

    EXPECT_EQ(outcome.get(), FodWaitOutcome::Lit);
}

// On a dark panel the wait ends once the touch ends and wake() asks again.
TEST_F(FodIlluminationTest, DarkPanelWaitEndsWithTheTouch) {
    const FodIllumination illumination(mPanelDir.path);
    std::atomic<bool> touchActive = true;

    auto outcome = std::async(std::launch::async, [&] {
        return illumination.waitUntilLit({
                .touchActive = [&] { return touchActive.load(); },
                .overlayReady = [] { return true; },
        });
    });
    touchActive = false;
    illumination.wake();

    EXPECT_EQ(outcome.get(), FodWaitOutcome::TouchEnded);
}

// A panel without fod_ui cannot report the FOD brightness, so the wait reports it as unavailable.
TEST_F(FodIlluminationTest, MissingFodUiIsUnavailable) {
    const FodIllumination illumination(std::string(mPanelDir.path) + "/missing");

    EXPECT_EQ(illumination.waitUntilLit({
                      .touchActive = [] { return true; },
                      .overlayReady = [] { return true; },
              }),
              FodWaitOutcome::Unavailable);
}

} // namespace

} // namespace fingerprint
} // namespace biometrics
} // namespace hardware
} // namespace android
} // namespace aidl
