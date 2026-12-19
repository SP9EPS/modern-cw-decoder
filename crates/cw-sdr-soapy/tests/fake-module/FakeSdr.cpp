// A small SoapySDR module for the tests of cw-sdr-soapy (T44.8): two simulated receivers, no hardware.
//   driver=fakesdr  native CS16 (full scale 32767), formats CS16 and CF32, a bias tee setting that is ON by default,
//                   rates 250000 / 1000000 / 2000000, a rate quirk (1500000 becomes 2000000), a centre quirk (14 MHz is
//                   tuned 5 kHz off), gains quantised to whole dB, fault injection through writeSetting("fault", ...),
//                   an antenna quirk ("SWAP" is refused but leaves the device on "AUX") and bias-T quirks through
//                   writeSetting("bias_mode", ...): "stuck" (a write of the bias tee is ignored), "noreadback" (the
//                   read after a write fails), "antenna_on" (a change of antenna switches the bias tee on), "" (none).
//   driver=fakertl  mimics an RTL-SDR (T44.27): driver key "RTLSDR", native CS8 (full scale 128), formats CS16 and CF32, a
//                   continuous rate range 225001-300000 and 900001-3200000 (so no list), tuner range 24-1766 MHz, gain
//                   range 0-50 dB, no bias tee setting, a complex tone of 10 kHz above the centre instead of the ramp.
//   driver=fakertl3 / fakertl4  (T44.29) an RTL-SDR as fakertl, but the driver reports manufacturer "RTLSDRBlog" and product "Blog V3" / "Blog V4"
//                   in its hardware info. The V3 refuses a frequency below 24 MHz unless the setting direct_samp is "2" (Q branch) and
//                   then takes 0.5-28.8 MHz; its setting reads back as written. The V4 takes 0-1766 MHz and has no direct_samp setting
//                   (a write is an error). Below 28.8 MHz both show a complex tone at the fixed RF frequency 7.035 MHz (so its offset from
//                   the centre depends on the centre); the V3 with direct_samp "0" is deaf there (tone at 0). Above it: the tone of fakertl.
//   driver=fakewide native CS32 (full scale 2147483647), formats CS16 and CF32 and CS32, no bias tee setting.
// The stream is a ramp: frame j has I = (j % 1000) * 10 and Q = -I (CS16), or I = 0.25, Q = -0.75 (CF32 of fakesdr) and
// I = (j % 1000) / 1000, Q = -I (CF32 of fakewide). Built by the test with g++ against libsoapysdr-dev.
#include <SoapySDR/Device.hpp>
#include <SoapySDR/Formats.hpp>
#include <SoapySDR/Registry.hpp>
#include <SoapySDR/Errors.h>
#include <chrono>
#include <cmath>
#include <cstring>
#include <stdexcept>
#include <thread>

namespace {
// state shared by all instances, so a test can look at it through a second instance
std::string g_bias = "true";
std::string g_fault;
std::string g_bias_mode;
bool g_bias_written = false;
std::string g_direct = "0";   // direct_samp of the fake Blog V3 (shared like the others)
int g_direct_writes = 0;      // how many times the setting was written, for the tests
}

class FakeSdr : public SoapySDR::Device {
public:
    explicit FakeSdr(bool wide, bool rtl = false, int blog = 0) : wide_(wide), rtl_(rtl), blog_(blog) {}

    std::string getDriverKey(void) const override { return rtl_ ? "RTLSDR" : (wide_ ? "fakewide" : "fakesdr"); }
    std::string getHardwareKey(void) const override { return "Fake"; }
    SoapySDR::Kwargs getHardwareInfo(void) const override {
        SoapySDR::Kwargs k;
        k["origin"] = "fake";
        if (blog_ == 3 || blog_ == 4) {
            k["manufacturer"] = "RTLSDRBlog";
            k["product"] = blog_ == 3 ? "Blog V3" : "Blog V4";
        } else if (rtl_) {
            k["manufacturer"] = "Realtek";
            k["product"] = "RTL2838UHIDIR";
        }
        return k;
    }
    size_t getNumChannels(const int direction) const override { return direction == SOAPY_SDR_RX ? 1 : 0; }

    std::vector<std::string> getStreamFormats(const int, const size_t) const override {
        if (wide_) return {SOAPY_SDR_CS16, SOAPY_SDR_CF32, SOAPY_SDR_CS32};
        if (rtl_) return {SOAPY_SDR_CS8, SOAPY_SDR_CS16, SOAPY_SDR_CF32};
        return {SOAPY_SDR_CS16, SOAPY_SDR_CF32};
    }
    std::string getNativeStreamFormat(const int, const size_t, double &fullScale) const override {
        if (wide_) { fullScale = 2147483647.0; return SOAPY_SDR_CS32; }
        if (rtl_) { fullScale = 128.0; return SOAPY_SDR_CS8; }
        fullScale = 32767.0;
        return SOAPY_SDR_CS16;
    }

    SoapySDR::Stream *setupStream(const int direction, const std::string &format, const std::vector<size_t> &,
                                  const SoapySDR::Kwargs &) override {
        if (direction != SOAPY_SDR_RX) throw std::runtime_error("receive only");
        if (format == SOAPY_SDR_CS16) return reinterpret_cast<SoapySDR::Stream *>(new int(0));
        if (format == SOAPY_SDR_CF32) return reinterpret_cast<SoapySDR::Stream *>(new int(1));
        throw std::runtime_error("format not supported: " + format);
    }
    void closeStream(SoapySDR::Stream *s) override { delete reinterpret_cast<int *>(s); }
    size_t getStreamMTU(SoapySDR::Stream *) const override { return 4096; }
    int activateStream(SoapySDR::Stream *, const int, const long long, const size_t) override {
        index_ = 0;
        produced_ = 0;
        t0_ = std::chrono::steady_clock::now();
        return 0;
    }
    int deactivateStream(SoapySDR::Stream *, const int, const long long) override { return 0; }
    int readStream(SoapySDR::Stream *s, void *const *buffs, const size_t numElems, int &flags, long long &timeNs,
                   const long) override {
        flags = 0;
        timeNs = 0;
        if (!g_fault.empty()) {
            std::string f = g_fault;
            g_fault.clear();
            if (f == "overflow") return SOAPY_SDR_OVERFLOW;
            if (f == "timeout") return SOAPY_SDR_TIMEOUT;
            if (f == "error") return SOAPY_SDR_STREAM_ERROR;
        }
        const size_t n = numElems < 4096 ? numElems : 4096;
        // pace at the sample rate
        produced_ += n;
        auto due = t0_ + std::chrono::duration<double>(double(produced_) / rate_);
        std::this_thread::sleep_until(due);
        const int kind = *reinterpret_cast<int *>(s);
        for (size_t k = 0; k < n; k++) {
            const unsigned long long j = (index_ + k) % 1000;
            if (rtl_) {
                // a tone 10 kHz above the centre, amplitude 0.3 of full scale; a Blog model below 28.8 MHz: the fixed RF 7.035 MHz
                double off = 10000.0;
                bool silent = false;
                if (blog_ != 0 && freq_ < 28.8e6) {
                    off = 7.035e6 - freq_;
                    silent = (blog_ == 3 && g_direct != "2");
                }
                const double ph = 2.0 * M_PI * off * double(index_ + k) / rate_;
                const double amp = silent ? 0.0 : 1.0;
                if (kind == 0) {
                    int16_t *p = static_cast<int16_t *>(buffs[0]);
                    p[2 * k] = static_cast<int16_t>(std::lround(amp * 9830.0 * std::cos(ph)));
                    p[2 * k + 1] = static_cast<int16_t>(std::lround(amp * 9830.0 * std::sin(ph)));
                } else {
                    float *p = static_cast<float *>(buffs[0]);
                    p[2 * k] = float(amp * 0.3 * std::cos(ph));
                    p[2 * k + 1] = float(amp * 0.3 * std::sin(ph));
                }
                continue;
            }
            if (kind == 0) {
                int16_t *p = static_cast<int16_t *>(buffs[0]);
                p[2 * k] = static_cast<int16_t>(j * 10);
                p[2 * k + 1] = static_cast<int16_t>(-static_cast<int>(j * 10));
            } else {
                float *p = static_cast<float *>(buffs[0]);
                if (wide_) {
                    p[2 * k] = float(j) / 1000.0f;
                    p[2 * k + 1] = -float(j) / 1000.0f;
                } else {
                    p[2 * k] = 0.25f;
                    p[2 * k + 1] = -0.75f;
                }
            }
        }
        index_ += n;
        return int(n);
    }

    std::vector<std::string> listAntennas(const int, const size_t) const override { return {"RX", "AUX"}; }
    void setAntenna(const int, const size_t, const std::string &name) override {
        if (name == "SWAP") { antenna_ = "AUX"; throw std::runtime_error("antenna switch failed half way"); }
        if (name != "RX" && name != "AUX") throw std::runtime_error("no such antenna");
        antenna_ = name;
        if (g_bias_mode == "antenna_on" && !wide_) g_bias = "true";
    }
    std::string getAntenna(const int, const size_t) const override { return antenna_; }

    std::vector<std::string> listGains(const int, const size_t) const override { return {"TOTAL"}; }
    bool hasGainMode(const int, const size_t) const override { return true; }
    void setGainMode(const int, const size_t, const bool automatic) override { agc_ = automatic; }
    bool getGainMode(const int, const size_t) const override { return agc_; }
    void setGain(const int, const size_t, const double value) override { gain_ = std::round(value); }
    double getGain(const int, const size_t) const override { return gain_; }
    SoapySDR::Range getGainRange(const int, const size_t) const override { return SoapySDR::Range(0.0, 50.0, 1.0); }

    void setFrequency(const int, const size_t, const double f, const SoapySDR::Kwargs &) override {
        if (blog_ == 4) {
            if (f < 0.0 || f > 1766e6) throw std::runtime_error("frequency out of range");
        } else if (blog_ == 3 && g_direct == "2") {
            if (f < 0.5e6 || f > 1766e6) throw std::runtime_error("frequency out of range");
        } else if (rtl_ && (f < 24e6 || f > 1766e6)) throw std::runtime_error("frequency out of range");
        if (!blog_ && (f < 100e3 || f > 2e9)) throw std::runtime_error("frequency out of range");
        freq_ = (f == 14e6) ? f + 5000.0 : f;
    }
    double getFrequency(const int, const size_t) const override { return freq_; }
    SoapySDR::RangeList getFrequencyRange(const int, const size_t) const override {
        if (blog_ == 4) return {SoapySDR::Range(0.0, 1766e6)};
        if (rtl_) return {SoapySDR::Range(24e6, 1766e6)};
        return {SoapySDR::Range(100e3, 2e9)};
    }

    void setSampleRate(const int, const size_t, const double rate) override {
        if (rtl_) {
            if ((rate >= 225001 && rate <= 300000) || (rate >= 900001 && rate <= 3200000)) rate_ = rate;
            else throw std::runtime_error("sample rate not offered");
            return;
        }
        if (rate == 1.5e6) rate_ = 2.0e6;
        else if (rate == 250e3 || rate == 1e6 || rate == 2e6) rate_ = rate;
        else throw std::runtime_error("sample rate not offered");
    }
    double getSampleRate(const int, const size_t) const override { return rate_; }
    SoapySDR::RangeList getSampleRateRange(const int, const size_t) const override {
        if (rtl_) return {SoapySDR::Range(225001, 300000), SoapySDR::Range(900001, 3200000)};
        return {SoapySDR::Range(250e3, 250e3), SoapySDR::Range(1e6, 1e6), SoapySDR::Range(2e6, 2e6)};
    }

    void writeSetting(const std::string &key, const std::string &value) override {
        if (key == "fault") { g_fault = value; return; }
        if (key == "direct_samp" && blog_ == 3) { g_direct = value; g_direct_writes++; return; }
        if (key == "bias_mode") { g_bias_mode = value; g_bias_written = false; return; }
        if (key == "biasT_ctrl" && !wide_ && !rtl_) {
            if (g_bias_mode != "stuck") g_bias = value;
            g_bias_written = true;
            return;
        }
        throw std::runtime_error("unknown setting " + key);
    }
    std::string readSetting(const std::string &key) const override {
        if (key == "direct_samp" && blog_ == 3) return g_direct;
        if (key == "direct_samp_writes") return std::to_string(g_direct_writes);
        if (key == "biasT_ctrl" && !wide_ && !rtl_) {
            if (g_bias_mode == "noreadback" && g_bias_written) throw std::runtime_error("cannot read the bias tee");
            return g_bias;
        }
        throw std::runtime_error("unknown setting " + key);
    }

private:
    bool wide_;
    bool rtl_;
    int blog_;
    std::string antenna_ = "RX";
    bool agc_ = false;
    double gain_ = 20.0;
    double freq_ = 7.0e6;
    double rate_ = 1.0e6;
    unsigned long long index_ = 0;
    unsigned long long produced_ = 0;
    std::chrono::steady_clock::time_point t0_ = std::chrono::steady_clock::now();
};

static SoapySDR::KwargsList findFake(const SoapySDR::Kwargs &) {
    SoapySDR::Kwargs k;
    k["driver"] = "fakesdr";
    k["serial"] = "FAKE0001";
    k["label"] = "Fake SDR for tests";
    return {k};
}
static SoapySDR::Device *makeFake(const SoapySDR::Kwargs &) { return new FakeSdr(false); }
static SoapySDR::KwargsList findWide(const SoapySDR::Kwargs &) {
    SoapySDR::Kwargs k;
    k["driver"] = "fakewide";
    k["label"] = "Fake wide ADC for tests";
    return {k};
}
static SoapySDR::Device *makeWide(const SoapySDR::Kwargs &) { return new FakeSdr(true); }

static SoapySDR::KwargsList findRtl(const SoapySDR::Kwargs &) {
    SoapySDR::Kwargs k;
    k["driver"] = "fakertl";
    k["label"] = "Fake RTL-SDR for tests";
    return {k};
}
static SoapySDR::Device *makeRtl(const SoapySDR::Kwargs &) { return new FakeSdr(false, true); }

static SoapySDR::KwargsList findBlog(const std::string &driver, const char *label) {
    SoapySDR::Kwargs k;
    k["driver"] = driver;
    k["label"] = label;
    return {k};
}
static SoapySDR::KwargsList findRtl3(const SoapySDR::Kwargs &) { return findBlog("fakertl3", "Fake RTL-SDR Blog V3 for tests"); }
static SoapySDR::KwargsList findRtl4(const SoapySDR::Kwargs &) { return findBlog("fakertl4", "Fake RTL-SDR Blog V4 for tests"); }
static SoapySDR::Device *makeRtl3(const SoapySDR::Kwargs &) { return new FakeSdr(false, true, 3); }
static SoapySDR::Device *makeRtl4(const SoapySDR::Kwargs &) { return new FakeSdr(false, true, 4); }

static SoapySDR::Registry registerFake("fakesdr", &findFake, &makeFake, SOAPY_SDR_ABI_VERSION);
static SoapySDR::Registry registerWide("fakewide", &findWide, &makeWide, SOAPY_SDR_ABI_VERSION);
static SoapySDR::Registry registerRtl("fakertl", &findRtl, &makeRtl, SOAPY_SDR_ABI_VERSION);
static SoapySDR::Registry registerRtl3("fakertl3", &findRtl3, &makeRtl3, SOAPY_SDR_ABI_VERSION);
static SoapySDR::Registry registerRtl4("fakertl4", &findRtl4, &makeRtl4, SOAPY_SDR_ABI_VERSION);
