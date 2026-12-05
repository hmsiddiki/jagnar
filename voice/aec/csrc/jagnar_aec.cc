// A small C interface over WebRTC's audio processing, used only for its echo canceller (AEC3): what the speaker
// plays goes in as the far end, the microphone's sound comes out with that sound taken away.
// Mono, float samples in [-1, 1], frames of 10 ms at 16, 32 or 48 kHz.

#include <memory>

#include "api/audio/audio_processing.h"
#include "api/scoped_refptr.h"

namespace {

struct Aec {
  webrtc::scoped_refptr<webrtc::AudioProcessing> apm;
  webrtc::StreamConfig stream;
};

}  // namespace

extern "C" {

void* jagnar_aec_new(int rate) {
  if (rate != 16000 && rate != 32000 && rate != 48000) {
    return nullptr;
  }
  webrtc::AudioProcessing::Config config;
  config.echo_canceller.enabled = true;
  config.echo_canceller.mobile_mode = false;
  // Takes the low hum away before the echo is measured (what WebRTC itself does with AEC3).
  config.high_pass_filter.enabled = true;
  // Gain and room noise are done after this, by the voice helper's own cleaning.
  config.noise_suppression.enabled = false;
  config.gain_controller1.enabled = false;
  config.gain_controller2.enabled = false;
  auto apm = webrtc::AudioProcessingBuilder().SetConfig(config).Create();
  if (!apm) {
    return nullptr;
  }
  auto* aec = new Aec{apm, webrtc::StreamConfig(rate, 1)};
  if (aec->apm->Initialize() != webrtc::AudioProcessing::kNoError) {
    delete aec;
    return nullptr;
  }
  return aec;
}

// One frame of what the speaker played. 0 when taken.
int jagnar_aec_render(void* handle, const float* frame) {
  auto* aec = static_cast<Aec*>(handle);
  const float* channels[1] = {frame};
  return aec->apm->AnalyzeReverseStream(channels, aec->stream);
}

// One frame of the microphone, cleaned in place. 0 when done.
int jagnar_aec_capture(void* handle, float* frame) {
  auto* aec = static_cast<Aec*>(handle);
  float* channels[1] = {frame};
  // AEC3 finds the delay between speaker and microphone on its own.
  aec->apm->set_stream_delay_ms(0);
  return aec->apm->ProcessStream(channels, aec->stream, aec->stream, channels);
}

void jagnar_aec_free(void* handle) {
  delete static_cast<Aec*>(handle);
}

}  // extern "C"
