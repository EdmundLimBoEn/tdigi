// SPDX-License-Identifier: GPL-3.0-or-later
// A test-only Soapy module. Each serial models a different driver behaviour.
#include <SoapySDR/Constants.h>
#include <SoapySDR/Device.hpp>
#include <SoapySDR/Errors.h>
#include <SoapySDR/Registry.hpp>
#include <SoapySDR/Version.hpp>
#include <algorithm>
#include <chrono>
#include <cmath>
#include <complex>
#include <cstdint>
#include <cstdlib>
#include <fstream>
#include <limits>
#include <stdexcept>
#include <thread>

namespace {
using namespace std::chrono_literals;
const std::string driver = "tdigi_fixture";
const std::vector<std::string> serials = {"cf32", "cs16", "fallback", "gap", "unplug", "bad-rate",
    "bad-frequency", "bad-scale", "setup-stall", "stream-stall", "overflow-stall", "corruption", "retune-generic"};
const size_t rate = 240000;
const size_t shortRead = 3001;

std::string root() {
    const char *dir = std::getenv("TDIGI_TEST_SOAPY_DIR");
    if (dir == nullptr) throw std::runtime_error("missing fixture directory");
    return dir;
}

struct ModuleLoad {
    ModuleLoad() {
        if (std::getenv("TDIGI_TEST_SOAPY_DIR") && std::ifstream(root() + "/module-loads"))
            std::ofstream(root() + "/module-loads", std::ios::app) << "loaded\n";
    }
} moduleLoad;

class Receiver final : public SoapySDR::Device {
    std::string serial, format;
    SoapySDR::Kwargs settings = {{"direct_samp", "2"}, {"biastee", "true"}};
    std::ifstream iq;
    double appliedRate = 0, center = 0, gain = 0;
    bool agc = false, active = false, waiting = false;
    bool changedOnActivation = false;
    size_t reads = 0, sample = 0, faults = 0, activations = 0;
    bool retunable() const { return serial.rfind("retune-", 0) == 0; }
    bool rtl() const { return serial == "v4l" || (retunable() && serial != "retune-generic"); }
    std::chrono::steady_clock::time_point drainDeadline;

    void log(const std::string &event) const {
        std::ofstream(root() + "/" + serial + ".log", std::ios::app) << event << '\n';
    }

public:
    explicit Receiver(const std::string &id) : serial(id), iq(root() + "/sample.cf32", std::ios::binary) {
        if (!iq) throw std::runtime_error("missing CF32 test input");
        if (rtl() && std::ifstream(root() + "/autostart-busy")) throw std::runtime_error("device busy");
        log("make");
    }
    ~Receiver() override { log("unmake"); }
    std::string getDriverKey() const override { return rtl() ? "rtlsdr" : driver; }
    std::string getHardwareKey() const override { return "TDIGI test receiver"; }
    size_t getNumChannels(int dir) const override {
        if (dir == SOAPY_SDR_RX && serial == "dual-rx") return 2;
        return (dir == SOAPY_SDR_RX || serial == "stream-stall") ? 1 : 0;
    }
    std::vector<std::string> getStreamFormats(int, size_t) const override {
        // List CS16 first to detect code that assumes the first advertised format is preferable.
        if (serial == "cs16" || serial == "bad-scale") return {"CS16"};
        return {"CS16", "CF32"};
    }
    std::string getNativeStreamFormat(int, size_t, double &fullScale) const override {
        fullScale = serial == "bad-scale" ? 0.0 : 2048.0;
        return "CS16";
    }
    SoapySDR::RangeList getSampleRateRange(int dir, size_t channel) const override {
        if (dir == SOAPY_SDR_RX && serial == "dual-rx" && channel == 1) return {{480000, 480000}};
        return {{rate, rate}};
    }
    void setSampleRate(int, size_t, double hz) override {
        if (serial == "setup-stall") {
            log("setting-rate");
            const auto deadline = std::chrono::steady_clock::now() + 2s;
            while (!std::ifstream(root() + "/resume-setup") && std::chrono::steady_clock::now() < deadline)
                std::this_thread::sleep_for(5ms);
        }
        appliedRate = hz + (serial == "bad-rate" ? 23 : 0);
    }
    double getSampleRate(int, size_t) const override { return appliedRate; }
    SoapySDR::RangeList getFrequencyRange(int, size_t) const override {
        return {{rtl() ? 24000000.0 : 100000.0, 30000000}};
    }
    void setFrequency(int, size_t, const std::string &component, double hz, const SoapySDR::Kwargs &) override {
        if (!rtl() || component != "RF") throw std::runtime_error("unsupported RF component");
        if (active) throw std::runtime_error("RF changed while old stream active");
        center = hz + (serial == "retune-bad" && activations > 0 ? 500000 : 0);
        log("RF " + std::to_string(static_cast<long>(hz)));
    }
    std::string readSetting(const std::string &key) const override { return settings.at(key); }
    void writeSetting(const std::string &key, const std::string &value) override {
        settings.at(key) = value;
        log(key + "=" + value);
    }
    void setFrequency(int, size_t, double hz, const SoapySDR::Kwargs &) override {
        if (active) throw std::runtime_error("RF changed while old stream active");
        center = rtl() ? std::max(24000000.0, hz) : hz + (serial == "bad-frequency" ? 500000 : 0);
        if (retunable()) log("RF " + std::to_string(static_cast<long>(hz)));
    }
    double getFrequency(int, size_t) const override { return center; }
    std::vector<std::string> listGains(int, size_t) const override { return {"TUNER"}; }
    SoapySDR::Range getGainRange(int, size_t) const override { return {0, 40, 0.1}; }
    bool hasGainMode(int, size_t) const override { return true; }
    void setGainMode(int, size_t, bool mode) override { agc = mode; log(mode ? "auto" : "manual"); }
    bool getGainMode(int, size_t) const override { return agc; }
    void setGain(int, size_t, double db) override { gain = db; log("gain " + std::to_string(db)); }
    double getGain(int, size_t) const override { return gain; }

    SoapySDR::Stream *setupStream(int dir, const std::string &fmt, const std::vector<size_t> &channels,
                                  const SoapySDR::Kwargs &) override {
        if (serial == "dual-rx") log("setup");
        if (dir != SOAPY_SDR_RX || channels != std::vector<size_t>{0} ||
            (fmt != "CF32" && fmt != "CS16") || (serial == "cs16" && fmt != "CS16"))
            throw std::runtime_error("unsupported channel or format");
        if (serial == "fallback" && fmt == "CF32") {
            log("reject-CF32");
            throw std::runtime_error("CF32 conversion unavailable");
        }
        format = fmt;
        log(fmt);
        return reinterpret_cast<SoapySDR::Stream *>(this);
    }
    size_t getStreamMTU(SoapySDR::Stream *) const override { return 8192; }
    void closeStream(SoapySDR::Stream *) override { log("close"); }
    int activateStream(SoapySDR::Stream *, int, long long, size_t) override {
        active = true;
        log("activate");
        ++activations;
        if (serial == "retune-ok") {
            std::string change;
            std::ifstream(root() + "/change-on-activate") >> change;
            if (change == "rate") appliedRate += 10000;
            if (change == "frequency") center += 500000;
            changedOnActivation = !change.empty();
        }
        if (retunable()) sample = 0;
        return 0;
    }
    int deactivateStream(SoapySDR::Stream *, int, long long) override {
        active = false;
        log("deactivate");
        return 0;
    }

    int readStream(SoapySDR::Stream *, void *const *buffers, size_t n, int &flags,
                   long long &timeNs, long timeoutUs) override {
        if (!active || timeoutUs <= 0 || timeoutUs > 1000000) return SOAPY_SDR_STREAM_ERROR;
        flags = 0;
        timeNs = 0;
        ++reads;
        if (changedOnActivation && !sample) log("read mismatched IQ");
        if (retunable()) {
            if (serial == "retune-stall" && activations == 2) {
                if (!waiting) log("waiting");
                waiting = true;
                std::this_thread::sleep_for(std::chrono::microseconds(timeoutUs));
                return SOAPY_SDR_TIMEOUT;
            }
            if (serial == "retune-late-gap" && reads == 1) {
                std::this_thread::sleep_for(5100ms);
                return SOAPY_SDR_OVERFLOW;
            }
            size_t count = std::min(n, shortRead);
            // Resume ordinary reads after six seconds so a broken deadline cannot hang the test.
            if (sample < 120 && ((serial == "retune-trickle-1" && activations == 1) ||
                                 (serial == "retune-trickle-2" && activations == 2))) {
                if (activations == 2 && sample == 60 && faults == 0) {
                    ++faults;
                    return SOAPY_SDR_OVERFLOW;
                }
                std::this_thread::sleep_for(50ms);
                count = 1;
            }
            const bool late = serial == "retune-late" && activations == 2;
            if (late) {
                // Pace one second of discarded IQ, then overrun the poll timeout.
                // The first usable read is late only if the exact discard counts.
                if (sample < rate) count = std::min(count, rate - sample);
                else if (sample == rate) std::this_thread::sleep_for(4200ms);
            }
            auto *out = static_cast<std::complex<float> *>(buffers[0]);
            for (size_t i = 0; i < count; ++i) {
                // Inject recognizably OLD samples throughout a full second of
                // the second activation. Then mark the new RF segment.
                const bool stale = activations == 2 && sample + i < rate;
                out[i] = {stale ? -1.0f : static_cast<float>(center), static_cast<float>(sample + i)};
            }
            sample += count;
            if (late || std::getenv("TDIGI_TEST_SOAPY_PACED"))
                std::this_thread::sleep_for(std::chrono::microseconds(count * 1000000 / rate));
            return static_cast<int>(count);
        }
        if (serial == "v4l" && agc && (reads == 1 || reads == 3)) return SOAPY_SDR_OVERFLOW;
        if (serial == "cf32" && reads == 1) return SOAPY_SDR_TIMEOUT;
        if (serial == "cf32" && reads == 2) return 0;
        if (reads > 1 && (serial == "stream-stall" || serial == "overflow-stall")) {
            if (!waiting) log("waiting");
            waiting = true;
            std::this_thread::sleep_for(std::chrono::microseconds(timeoutUs));
            return serial == "stream-stall" ? SOAPY_SDR_TIMEOUT : SOAPY_SDR_OVERFLOW;
        }
        if (reads == 2 && serial == "corruption") return SOAPY_SDR_CORRUPTION;
        if (reads > 1 && serial == "unplug") return SOAPY_SDR_STREAM_ERROR;

        size_t count = std::min(n, shortRead);
        if (serial == "gap" && faults < 2) {
            const size_t breakAt = 14 * rate;
            if (sample == breakAt) {
                ++faults;
                if (faults == 1) return SOAPY_SDR_OVERFLOW;
                // A known-length CF32 corruption follows an unknown-length overflow.
                count = std::min<size_t>(37, count);
                std::fill_n(static_cast<std::complex<float> *>(buffers[0]), count,
                            std::complex<float>(std::numeric_limits<float>::quiet_NaN(), 0));
                iq.clear();
                iq.seekg(0);
                sample = 0;
                return static_cast<int>(count);
            }
            count = std::min(count, breakAt - sample);
        }
        // Extra silence after the slot lets the receiver's FIR/resampler deliver its tail.
        if (sample >= rate * 16) {
            // Keep the live receiver on air until jt9 publishes the completed slot.
            if (drainDeadline == std::chrono::steady_clock::time_point{})
                drainDeadline = std::chrono::steady_clock::now() + 20s;
            if (std::chrono::steady_clock::now() >= drainDeadline) return SOAPY_SDR_STREAM_ERROR;
            std::this_thread::sleep_for(25ms);
            count = 1;
        }
        std::vector<std::complex<float>> values(count);
        iq.read(reinterpret_cast<char *>(values.data()), count * sizeof(values.front()));
        if (serial == "v4l") {
            for (size_t i = 0; i < count; ++i) values[i] = {static_cast<float>(sample + i), 0};
        }
        if (format == "CF32") {
            std::copy(values.begin(), values.end(), static_cast<std::complex<float> *>(buffers[0]));
        } else {
            auto *out = static_cast<std::complex<int16_t> *>(buffers[0]);
            auto quantize = [](float v) {
                return static_cast<int16_t>(std::lround(std::clamp(v, -1.f, 1.f) * 2048));
            };
            for (size_t i = 0; i < count; ++i) out[i] = {quantize(values[i].real()), quantize(values[i].imag())};
        }
        sample += count;
        return static_cast<int>(count);
    }
};

SoapySDR::KwargsList findDevices(const SoapySDR::Kwargs &args) {
    SoapySDR::KwargsList found;
    if (std::getenv("TDIGI_TEST_SOAPY_DIR") && std::ifstream(root() + "/enumerate-none")) return found;
    static const std::vector<std::string> dualRx = {"dual-rx"};
    const bool onlyDualRx = std::getenv("TDIGI_TEST_SOAPY_DIR") && std::ifstream(root() + "/dual-rx");
    for (const auto &serial : onlyDualRx ? dualRx : serials) {
        if (args.count("serial") && args.at("serial") != serial) continue;
        found.push_back({{"driver", driver}, {"serial", serial}, {"label", "Test " + serial},
                         {"fixture_key", "enumerated-only"}});
    }
    return found;
}
SoapySDR::Device *makeDevice(const SoapySDR::Kwargs &args) {
    if (args.at("fixture_key") != "enumerated-only") throw std::runtime_error("lost enumerated selector");
    return new Receiver(args.at("serial"));
}
SoapySDR::KwargsList findBlog(const SoapySDR::Kwargs &args) {
    SoapySDR::KwargsList found;
    if (std::getenv("TDIGI_TEST_SOAPY_DIR") && (std::ifstream(root() + "/autostart-none") || std::ifstream(root() + "/enumerate-none"))) return found;
    for (const auto &serial : {"v4l", "shared", "shared", "retune-ok", "retune-bad", "retune-stall",
                               "retune-trickle-1", "retune-trickle-2", "retune-late-gap", "retune-late"}) {
        if (args.count("serial") && args.at("serial") != serial) continue;
        found.push_back({{"driver", "rtlsdr"}, {"serial", serial}, {"manufacturer", "RTLSDRBlog"},
                         {"product", "Blog V4L"}, {"rtl", std::to_string(found.size())},
                         {"fixture_key", "enumerated-only"}});
    }
    return found;
}
SoapySDR::Registry registry(driver, findDevices, makeDevice, SOAPY_SDR_ABI_VERSION);
SoapySDR::Registry rtlRegistry("rtlsdr", findBlog, makeDevice, SOAPY_SDR_ABI_VERSION);
}
