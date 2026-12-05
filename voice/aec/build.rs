//! Builds WebRTC's audio processing (for its echo canceller, AEC3) and the bits of Abseil it uses, from the source in
//! third_party/, with the cc crate only: no meson, ninja, cmake or Python on the build machines, nothing installed
//! on the user's computer. The file lists follow webrtc-audio-processing 2.1's meson.build files.

use std::path::{Path, PathBuf};

const RTC_BASE: &[&str] = &[
    "checks.cc",
    "containers/flat_tree.cc",
    "event.cc",
    "event_tracer.cc",
    "experiments/field_trial_parser.cc",
    "logging.cc",
    "memory/aligned_malloc.cc",
    "platform_thread.cc",
    "platform_thread_types.cc",
    "race_checker.cc",
    "random.cc",
    "string_encode.cc",
    "string_to_number.cc",
    "string_utils.cc",
    "strings/string_builder.cc",
    "synchronization/sequence_checker_internal.cc",
    "synchronization/yield_policy.cc",
    "system/file_wrapper.cc",
    "system_time.cc",
    "time_utils.cc",
    "zero_memory.cc",
];

const API: &[&str] = &[
    "audio/audio_frame.cc",
    "audio/audio_processing.cc",
    "audio/audio_processing_statistics.cc",
    "audio/channel_layout.cc",
    "audio/echo_canceller3_config.cc",
    "rtp_headers.cc",
    "rtp_packet_info.cc",
    "task_queue/task_queue_base.cc",
    "units/frequency.cc",
    "units/time_delta.cc",
    "units/timestamp.cc",
    "video/color_space.cc",
    "video/hdr_metadata.cc",
    "video/video_content_type.cc",
    "video/video_timing.cc",
];

const SYSTEM_WRAPPERS: &[&str] = &[
    "source/cpu_features.cc",
    "source/denormal_disabler.cc",
    "source/field_trial.cc",
    "source/metrics.cc",
    "source/sleep.cc",
];

const COMMON_AUDIO: &[&str] = &[
    "audio_converter.cc",
    "audio_util.cc",
    "channel_buffer.cc",
    "fir_filter_c.cc",
    "fir_filter_factory.cc",
    "resampler/push_resampler.cc",
    "resampler/push_sinc_resampler.cc",
    "resampler/resampler.cc",
    "resampler/sinc_resampler.cc",
    "resampler/sinusoidal_linear_chirp_source.cc",
    "ring_buffer.c",
    "signal_processing/auto_correlation.c",
    "signal_processing/auto_corr_to_refl_coef.c",
    "signal_processing/complex_bit_reverse.c",
    "signal_processing/complex_fft.c",
    "signal_processing/copy_set_operations.c",
    "signal_processing/cross_correlation.c",
    "signal_processing/division_operations.c",
    "signal_processing/dot_product_with_scale.cc",
    "signal_processing/downsample_fast.c",
    "signal_processing/filter_ar.c",
    "signal_processing/filter_ar_fast_q12.c",
    "signal_processing/energy.c",
    "signal_processing/filter_ma_fast_q12.c",
    "signal_processing/get_hanning_window.c",
    "signal_processing/get_scaling_square.c",
    "signal_processing/ilbc_specific_functions.c",
    "signal_processing/levinson_durbin.c",
    "signal_processing/lpc_to_refl_coef.c",
    "signal_processing/min_max_operations.c",
    "signal_processing/randomization_functions.c",
    "signal_processing/real_fft.c",
    "signal_processing/refl_coef_to_lpc.c",
    "signal_processing/resample_48khz.c",
    "signal_processing/resample_by_2.c",
    "signal_processing/resample_by_2_internal.c",
    "signal_processing/resample.c",
    "signal_processing/resample_fractional.c",
    "signal_processing/spl_init.c",
    "signal_processing/spl_inl.c",
    "signal_processing/splitting_filter.c",
    "signal_processing/spl_sqrt.c",
    "signal_processing/sqrt_of_one_minus_x_squared.c",
    "signal_processing/vector_scaling_operations.c",
    "smoothing_filter.cc",
    "third_party/ooura/fft_size_128/ooura_fft.cc",
    "third_party/ooura/fft_size_256/fft4g.cc",
    "third_party/spl_sqrt_floor/spl_sqrt_floor.c",
    "vad/vad.cc",
    "vad/vad_core.c",
    "vad/vad_filterbank.c",
    "vad/vad_gmm.c",
    "vad/vad_sp.c",
    "vad/webrtc_vad.c",
];
const COMMON_AUDIO_SSE2: &[&str] =
    &["fir_filter_sse.cc", "resampler/sinc_resampler_sse.cc", "third_party/ooura/fft_size_128/ooura_fft_sse2.cc"];
const COMMON_AUDIO_AVX2: &[&str] = &["fir_filter_avx2.cc", "resampler/sinc_resampler_avx2.cc"];
const COMMON_AUDIO_NEON: &[&str] = &[
    "fir_filter_neon.cc",
    "resampler/sinc_resampler_neon.cc",
    "signal_processing/cross_correlation_neon.c",
    "signal_processing/downsample_fast_neon.c",
    "signal_processing/min_max_operations_neon.c",
    "third_party/ooura/fft_size_128/ooura_fft_neon.cc",
];

const APM: &[&str] = &[
    "aec_dump/null_aec_dump_factory.cc",
    "aec3/adaptive_fir_filter.cc",
    "aec3/adaptive_fir_filter_erl.cc",
    "aec3/aec3_common.cc",
    "aec3/aec3_fft.cc",
    "aec3/aec_state.cc",
    "aec3/alignment_mixer.cc",
    "aec3/api_call_jitter_metrics.cc",
    "aec3/block_buffer.cc",
    "aec3/block_delay_buffer.cc",
    "aec3/block_framer.cc",
    "aec3/block_processor.cc",
    "aec3/block_processor_metrics.cc",
    "aec3/clockdrift_detector.cc",
    "aec3/coarse_filter_update_gain.cc",
    "aec3/comfort_noise_generator.cc",
    "aec3/config_selector.cc",
    "aec3/decimator.cc",
    "aec3/dominant_nearend_detector.cc",
    "aec3/downsampled_render_buffer.cc",
    "aec3/echo_audibility.cc",
    "aec3/echo_canceller3.cc",
    "aec3/echo_path_delay_estimator.cc",
    "aec3/echo_path_variability.cc",
    "aec3/echo_remover.cc",
    "aec3/echo_remover_metrics.cc",
    "aec3/erle_estimator.cc",
    "aec3/erl_estimator.cc",
    "aec3/fft_buffer.cc",
    "aec3/filter_analyzer.cc",
    "aec3/frame_blocker.cc",
    "aec3/fullband_erle_estimator.cc",
    "aec3/matched_filter.cc",
    "aec3/matched_filter_lag_aggregator.cc",
    "aec3/moving_average.cc",
    "aec3/multi_channel_content_detector.cc",
    "aec3/refined_filter_update_gain.cc",
    "aec3/render_buffer.cc",
    "aec3/render_delay_buffer.cc",
    "aec3/render_delay_controller.cc",
    "aec3/render_delay_controller_metrics.cc",
    "aec3/render_signal_analyzer.cc",
    "aec3/residual_echo_estimator.cc",
    "aec3/reverb_decay_estimator.cc",
    "aec3/reverb_frequency_response.cc",
    "aec3/reverb_model.cc",
    "aec3/reverb_model_estimator.cc",
    "aec3/signal_dependent_erle_estimator.cc",
    "aec3/spectrum_buffer.cc",
    "aec3/stationarity_estimator.cc",
    "aec3/subband_erle_estimator.cc",
    "aec3/subband_nearend_detector.cc",
    "aec3/subtractor.cc",
    "aec3/subtractor_output_analyzer.cc",
    "aec3/subtractor_output.cc",
    "aec3/suppression_filter.cc",
    "aec3/suppression_gain.cc",
    "aec3/transparent_mode.cc",
    "aecm/aecm_core.cc",
    "aecm/aecm_core_c.cc",
    "aecm/echo_control_mobile.cc",
    "agc/agc.cc",
    "agc/agc_manager_direct.cc",
    "agc/legacy/analog_agc.cc",
    "agc/legacy/digital_agc.cc",
    "agc/loudness_histogram.cc",
    "agc/utility.cc",
    "agc2/adaptive_digital_gain_controller.cc",
    "agc2/agc2_testing_common.cc",
    "agc2/biquad_filter.cc",
    "agc2/clipping_predictor.cc",
    "agc2/clipping_predictor_level_buffer.cc",
    "agc2/compute_interpolated_gain_curve.cc",
    "agc2/cpu_features.cc",
    "agc2/fixed_digital_level_estimator.cc",
    "agc2/gain_applier.cc",
    "agc2/input_volume_controller.cc",
    "agc2/input_volume_stats_reporter.cc",
    "agc2/interpolated_gain_curve.cc",
    "agc2/limiter.cc",
    "agc2/limiter_db_gain_curve.cc",
    "agc2/noise_level_estimator.cc",
    "agc2/rnn_vad/auto_correlation.cc",
    "agc2/rnn_vad/features_extraction.cc",
    "agc2/rnn_vad/lp_residual.cc",
    "agc2/rnn_vad/pitch_search.cc",
    "agc2/rnn_vad/pitch_search_internal.cc",
    "agc2/rnn_vad/rnn.cc",
    "agc2/rnn_vad/rnn_fc.cc",
    "agc2/rnn_vad/rnn_gru.cc",
    "agc2/rnn_vad/spectral_features.cc",
    "agc2/rnn_vad/spectral_features_internal.cc",
    "agc2/saturation_protector.cc",
    "agc2/saturation_protector_buffer.cc",
    "agc2/speech_level_estimator.cc",
    "agc2/speech_probability_buffer.cc",
    "agc2/vad_wrapper.cc",
    "agc2/vector_float_frame.cc",
    "audio_buffer.cc",
    "audio_processing_builder_impl.cc",
    "audio_processing_impl.cc",
    "capture_levels_adjuster/audio_samples_scaler.cc",
    "capture_levels_adjuster/capture_levels_adjuster.cc",
    "echo_control_mobile_impl.cc",
    "echo_detector/circular_buffer.cc",
    "echo_detector/mean_variance_estimator.cc",
    "echo_detector/moving_max.cc",
    "echo_detector/normalized_covariance_estimator.cc",
    "gain_control_impl.cc",
    "gain_controller2.cc",
    "high_pass_filter.cc",
    "include/aec_dump.cc",
    "include/audio_frame_proxies.cc",
    "logging/apm_data_dumper.cc",
    "ns/fast_math.cc",
    "ns/histograms.cc",
    "ns/noise_estimator.cc",
    "ns/noise_suppressor.cc",
    "ns/ns_fft.cc",
    "ns/prior_signal_model.cc",
    "ns/prior_signal_model_estimator.cc",
    "ns/quantile_noise_estimator.cc",
    "ns/signal_model.cc",
    "ns/signal_model_estimator.cc",
    "ns/speech_probability_estimator.cc",
    "ns/suppression_params.cc",
    "ns/wiener_filter.cc",
    "residual_echo_detector.cc",
    "rms_level.cc",
    "splitting_filter.cc",
    "three_band_filter_bank.cc",
    "utility/cascaded_biquad_filter.cc",
    "utility/delay_estimator.cc",
    "utility/delay_estimator_wrapper.cc",
    "utility/pffft_wrapper.cc",
    "vad/gmm.cc",
    "vad/pitch_based_vad.cc",
    "vad/pitch_internal.cc",
    "vad/pole_zero_filter.cc",
    "vad/standalone_vad.cc",
    "vad/vad_audio_proc.cc",
    "vad/vad_circular_buffer.cc",
    "vad/voice_activity_detector.cc",
];
const APM_AVX2: &[&str] = &[
    "aec3/adaptive_fir_filter_avx2.cc",
    "aec3/adaptive_fir_filter_erl_avx2.cc",
    "aec3/fft_data_avx2.cc",
    "aec3/matched_filter_avx2.cc",
    "aec3/vector_math_avx2.cc",
    "agc2/rnn_vad/vector_math_avx2.cc",
];
const APM_NEON: &[&str] = &["aecm/aecm_core_neon.cc"];

const OTHER_C: &[&str] = &[
    "modules/audio_coding/codecs/isac/main/source/filter_functions.c",
    "modules/audio_coding/codecs/isac/main/source/isac_vad.c",
    "modules/audio_coding/codecs/isac/main/source/pitch_estimator.c",
    "modules/audio_coding/codecs/isac/main/source/pitch_filter.c",
    "modules/third_party/fft/fft.c",
];

/// The Abseil sources the WebRTC code needs (the rest of what it uses is headers only).
const ABSL: &[&str] = &[
    "base/internal/raw_logging.cc",
    "base/internal/throw_delegate.cc",
    "base/log_severity.cc",
    "numeric/int128.cc",
    "strings/ascii.cc",
    "strings/charconv.cc",
    "strings/internal/charconv_bigint.cc",
    "strings/internal/charconv_parse.cc",
    "strings/internal/memutil.cc",
    "strings/match.cc",
    "strings/numbers.cc",
    "strings/str_cat.cc",
    "strings/string_view.cc",
];

struct Target {
    os: String,
    arch: String,
    msvc: bool,
}

impl Target {
    fn x86(&self) -> bool {
        self.arch == "x86_64" || self.arch == "x86"
    }
    fn arm64(&self) -> bool {
        self.arch == "aarch64"
    }
}

fn base(t: &Target, root: &Path, cpp: bool) -> cc::Build {
    let mut b = cc::Build::new();
    b.cpp(cpp)
        .include(root.join("third_party/webrtc"))
        .include(root.join("third_party"))
        .include(root.join("third_party/absl"))
        .warnings(false)
        .extra_warnings(false)
        .define("WEBRTC_LIBRARY_IMPL", None)
        .define("WEBRTC_APM_DEBUG_DUMP", "0")
        .define("_WINSOCKAPI_", None)
        .define("NDEBUG", None);
    if cpp {
        // WebRTC uses designated initializers, which GCC and Clang take in C++17 but MSVC only in C++20.
        b.std(if t.msvc { "c++20" } else { "c++17" });
    } else if !t.msvc {
        b.std("c11");
    }
    if t.msvc {
        // Abseil and WebRTC both need the standard-conforming preprocessor and say so loudly otherwise.
        b.flag("/Zc:__cplusplus").flag("/Zc:preprocessor").flag("/utf-8").flag("/EHsc").flag("/w");
    } else {
        b.flag("-w");
    }
    match t.os.as_str() {
        "windows" => {
            b.define("WEBRTC_WIN", None)
                .define("_WIN32", None)
                .define("__STDC_FORMAT_MACROS", "1")
                .define("NOMINMAX", None)
                .define("_USE_MATH_DEFINES", None);
        }
        "macos" => {
            b.define("WEBRTC_MAC", None).define("WEBRTC_POSIX", None);
        }
        "linux" => {
            b.define("WEBRTC_LINUX", None).define("WEBRTC_POSIX", None);
        }
        other => panic!("jagnar-aec: no build for {other}"),
    }
    if t.x86() {
        b.define("WEBRTC_ENABLE_AVX2", None);
    }
    if t.arm64() {
        b.define("WEBRTC_ARCH_ARM64", None).define("WEBRTC_HAS_NEON", None);
    }
    b
}

fn files(dir: &Path, list: &[&str]) -> Vec<PathBuf> {
    list.iter().map(|f| dir.join(f)).collect()
}

fn objects(mut b: cc::Build, srcs: Vec<PathBuf>) -> Vec<PathBuf> {
    for s in &srcs {
        assert!(s.exists(), "jagnar-aec: missing source {}", s.display());
        println!("cargo:rerun-if-changed={}", s.display());
    }
    b.files(srcs);
    b.compile_intermediates()
}

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let t = Target {
        os: std::env::var("CARGO_CFG_TARGET_OS").unwrap(),
        arch: std::env::var("CARGO_CFG_TARGET_ARCH").unwrap(),
        msvc: std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc"),
    };
    let w = root.join("third_party/webrtc");
    let ca = w.join("common_audio");
    let apm = w.join("modules/audio_processing");

    // C++ at the plain level, all in one go.
    let mut cpp = Vec::new();
    cpp.extend(files(&w.join("rtc_base"), RTC_BASE));
    cpp.extend(files(&w.join("api"), API));
    cpp.extend(files(&w.join("system_wrappers"), SYSTEM_WRAPPERS));
    cpp.extend(files(&w.join("third_party/rnnoise/src"), &["rnn_vad_weights.cc"]));
    cpp.extend(files(&apm, APM));
    cpp.extend(files(&root.join("third_party/absl/absl"), ABSL));
    cpp.push(root.join("csrc/jagnar_aec.cc"));
    let mut c = Vec::new();
    for f in COMMON_AUDIO {
        if f.ends_with(".c") {
            c.push(ca.join(f));
        } else {
            cpp.push(ca.join(f));
        }
    }
    c.extend(files(&w, OTHER_C));
    if t.arm64() {
        for f in COMMON_AUDIO_NEON {
            if f.ends_with(".c") {
                c.push(ca.join(f));
            } else {
                cpp.push(ca.join(f));
            }
        }
        cpp.extend(files(&apm, APM_NEON));
    }

    let mut objs = objects(base(&t, &root, true), cpp);
    objs.extend(objects(base(&t, &root, false), c));
    let mut pffft = base(&t, &root, false);
    pffft.define("_GNU_SOURCE", None);
    objs.extend(objects(pffft, files(&w.join("third_party/pffft/src"), &["pffft.c"])));
    if t.x86() {
        // SIMD parts are in files of their own, picked at run time by what the processor has.
        let mut sse = base(&t, &root, true);
        if !t.msvc {
            sse.flag("-msse2");
        }
        objs.extend(objects(sse, files(&ca, COMMON_AUDIO_SSE2)));
        let mut avx = base(&t, &root, true);
        if t.msvc {
            avx.flag("/arch:AVX2");
        } else {
            avx.flag("-mavx2").flag("-mfma");
        }
        let mut avx_files = files(&ca, COMMON_AUDIO_AVX2);
        avx_files.extend(files(&apm, APM_AVX2));
        objs.extend(objects(avx, avx_files));
    }

    // Everything in one static library, so the link order between parts never matters.
    let mut lib = cc::Build::new();
    lib.cpp(true).objects(objs);
    lib.compile("jagnar_aec");
    match t.os.as_str() {
        "windows" => println!("cargo:rustc-link-lib=winmm"),
        "macos" => println!("cargo:rustc-link-lib=framework=Foundation"),
        _ => println!("cargo:rustc-link-lib=pthread"),
    }
    println!("cargo:rerun-if-changed=build.rs");
}
