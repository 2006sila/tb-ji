#include <emmintrin.h>
#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/dict.h>
#include <libavutil/pixdesc.h>
#include <libswscale/swscale.h>

/*
 * The character canvas is at most 1024 physical pixels, so 4096x4096
 * (16,777,216 pixels) is four times the largest on-screen surface, while
 * ordinary 640x640 transparent WebM clips stay far below the budget. This is
 * a per-frame dimension cap, not a peak-memory guarantee.
 */
#define TBJI_MAX_DECODE_PIXELS (4096LL * 4096LL)
#define TBJI_MAX_DECODE_SIDE 8192

typedef struct {
    AVFormatContext *format;
    AVCodecContext *codec;
    AVPacket *packet;
    AVFrame *frame;
    struct SwsContext *scale;
    int input_width;
    int input_height;
    int pixel_format;
    enum AVColorSpace color_space;
    enum AVColorRange color_range;
    int stream;
    int canvas;
    int source_width;
    int source_height;
    int still;
    int draining;
    AVRational time_base;
    int64_t fallback_duration;
} Decoder;

static int fail(char *error, size_t capacity, const char *action, int result) {
    char detail[AV_ERROR_MAX_STRING_SIZE];
    av_strerror(result, detail, sizeof detail);
    snprintf(error, capacity, "%s: %s", action, detail);
    return -1;
}

/*
 * Matroska exposes coded dimensions before avformat_find_stream_info(), and
 * that function probes every video stream it finds. The player consumes a
 * single video track, so extra video tracks are rejected instead of probed:
 * the stream checked here is the same stream the probe decoder and the
 * playback decoder receive. This and the per-frame check in scale_frame()
 * bound declared/probed and decoded dimensions respectively; neither is a
 * peak-memory guarantee, because libvpx-vp9 manages its own reference frame
 * buffers.
 */
static int single_video_stream(const AVFormatContext *format, char *error, size_t capacity) {
    int found = -1;
    for (unsigned index = 0; index < format->nb_streams; ++index) {
        if (format->streams[index]->codecpar->codec_type != AVMEDIA_TYPE_VIDEO) continue;
        if (found >= 0) {
            snprintf(error, capacity, "media file has multiple video streams");
            return -1;
        }
        found = (int)index;
    }
    if (found < 0) snprintf(error, capacity, "media file has no video stream");
    return found;
}

static int validate_stream_size(const AVCodecParameters *parameters, int require_dimensions,
                                const char *what, char *error, size_t capacity) {
    int64_t width = parameters->width;
    int64_t height = parameters->height;
    if (width <= 0 || height <= 0) {
        if (!require_dimensions) return 0;
        snprintf(error, capacity, "%s declares no dimensions", what);
        return -1;
    }
    if (width > TBJI_MAX_DECODE_SIDE || height > TBJI_MAX_DECODE_SIDE) {
        snprintf(error, capacity, "%s is %lldx%lld, outside the %d pixel limit", what,
            (long long)width, (long long)height, TBJI_MAX_DECODE_SIDE);
        return -1;
    }
    if (width > TBJI_MAX_DECODE_PIXELS / height) {
        snprintf(error, capacity, "%s is %lldx%lld, above the %lld pixel decode budget", what,
            (long long)width, (long long)height, (long long)TBJI_MAX_DECODE_PIXELS);
        return -1;
    }
    return 0;
}

static int read_stream_info(Decoder *video) {
    /* single_video_stream() already guaranteed one video stream. */
    unsigned count = video->format->nb_streams;
    AVDictionary **options = calloc(count, sizeof *options);
    if (!options) return AVERROR(ENOMEM);
    char pixels[32];
    snprintf(pixels, sizeof pixels, "%lld", (long long)TBJI_MAX_DECODE_PIXELS);
    int result = 0;
    for (unsigned index = 0; index < count && result >= 0; ++index) {
        if (video->format->streams[index]->codecpar->codec_type == AVMEDIA_TYPE_VIDEO) {
            result = av_dict_set(&options[index], "max_pixels", pixels, 0);
        }
    }
    if (result >= 0) result = avformat_find_stream_info(video->format, options);
    for (unsigned index = 0; index < count; ++index) av_dict_free(&options[index]);
    free(options);
    return result;
}

void tbji_video_close(Decoder *video) {
    sws_freeContext(video->scale);
    av_frame_free(&video->frame);
    av_packet_free(&video->packet);
    avcodec_free_context(&video->codec);
    avformat_close_input(&video->format);
    free(video);
}

Decoder *tbji_video_open(const char *path, int width, int height, int still,
                         char *error, size_t capacity) {
    Decoder *video = calloc(1, sizeof *video);
    if (!video) {
        fail(error, capacity, "allocate decoder", AVERROR(ENOMEM));
        return NULL;
    }
    const char *action = "open media file";
    const AVInputFormat *input = av_find_input_format(still ? "png_pipe" : "matroska");
    int result = input ? avformat_open_input(&video->format, path, input, NULL) : AVERROR_DEMUXER_NOT_FOUND;
    if (result < 0) goto failed;
    int stream_index = single_video_stream(video->format, error, capacity);
    if (stream_index < 0) {
        tbji_video_close(video);
        return NULL;
    }
    AVStream *stream = video->format->streams[stream_index];
    if (stream->codecpar->codec_id != (still ? AV_CODEC_ID_PNG : AV_CODEC_ID_VP9)) {
        snprintf(error, capacity, "unexpected media codec");
        tbji_video_close(video);
        return NULL;
    }
    if (validate_stream_size(stream->codecpar, !still, "declared video", error, capacity) < 0) {
        tbji_video_close(video);
        return NULL;
    }
    action = "read media stream information";
    result = read_stream_info(video);
    if (result < 0) goto failed;
    /* find_stream_info() can refine the stream dimensions from the probe. */
    stream = video->format->streams[stream_index];
    if (validate_stream_size(stream->codecpar, !still, "video stream", error, capacity) < 0) {
        tbji_video_close(video);
        return NULL;
    }
    video->stream = stream_index;
    if ((width == 0) != (height == 0)) {
        snprintf(error, capacity, "source dimensions must be both zero or both positive");
        tbji_video_close(video);
        return NULL;
    }
    if (width > TBJI_MAX_DECODE_SIDE || height > TBJI_MAX_DECODE_SIDE) {
        snprintf(error, capacity, "manifest canvas is %dx%d, outside the %d pixel limit", width,
            height, TBJI_MAX_DECODE_SIDE);
        tbji_video_close(video);
        return NULL;
    }
    if (width > 0 && (int64_t)width > TBJI_MAX_DECODE_PIXELS / height) {
        snprintf(error, capacity, "manifest canvas is %dx%d, above the %lld pixel decode budget",
            width, height, (long long)TBJI_MAX_DECODE_PIXELS);
        tbji_video_close(video);
        return NULL;
    }
    video->source_width = width;
    video->source_height = height;
    video->still = still;
    action = "find media decoder";
    const AVCodec *codec = avcodec_find_decoder_by_name(still ? "png" : "libvpx-vp9");
    result = AVERROR_DECODER_NOT_FOUND;
    if (!codec) goto failed;
    action = "allocate video buffers";
    result = AVERROR(ENOMEM);
    video->codec = avcodec_alloc_context3(codec);
    video->packet = av_packet_alloc();
    video->frame = av_frame_alloc();
    if (!video->codec || !video->packet || !video->frame) goto failed;
    action = "copy stream options";
    result = avcodec_parameters_to_context(video->codec, stream->codecpar);
    if (result < 0) goto failed;
    /* libvpx allocates its own external frame buffers, so this option only
       guards decoders that allocate through ff_get_buffer(); scale_frame()
       applies the same budget to every decoded frame. */
    video->codec->max_pixels = TBJI_MAX_DECODE_PIXELS;
    action = "open media decoder";
    video->codec->pkt_timebase = stream->time_base;
    video->codec->thread_count = 1;
    result = avcodec_open2(video->codec, codec, NULL);
    if (result < 0) goto failed;
    video->time_base = stream->time_base;
    AVRational rate = av_guess_frame_rate(video->format, stream, NULL);
    if (rate.num > 0 && rate.den > 0) {
        video->fallback_duration = av_rescale_q(1, av_inv_q(rate), AV_TIME_BASE_Q);
    }
    return video;

failed:
    fail(error, capacity, action, result);
    tbji_video_close(video);
    return NULL;
}

int64_t tbji_video_duration(Decoder *video) {
    AVStream *stream = video->format->streams[video->stream];
    if (stream->duration > 0 && stream->time_base.den > 0) {
        int64_t duration = av_rescale_q(stream->duration, stream->time_base, AV_TIME_BASE_Q);
        if (duration > 0) return duration;
    }
    return video->format->duration > 0 ? video->format->duration : 0;
}

void tbji_video_size(const Decoder *video, uint32_t *width, uint32_t *height) {
    *width = (uint32_t)video->source_width;
    *height = (uint32_t)video->source_height;
}

int tbji_video_seek(Decoder *video, int64_t timestamp_us, char *error, size_t capacity) {
    if (!video || !video->format || !video->codec || video->stream < 0) {
        snprintf(error, capacity, "invalid decoder");
        return -1;
    }
    if (timestamp_us < 0) timestamp_us = 0;
    AVStream *stream = video->format->streams[video->stream];
    int64_t timestamp = av_rescale_q(timestamp_us, AV_TIME_BASE_Q, stream->time_base);
    int result = av_seek_frame(video->format, video->stream, timestamp, AVSEEK_FLAG_BACKWARD);
    if (result < 0) return fail(error, capacity, "seek media", result);
    avcodec_flush_buffers(video->codec);
    av_packet_unref(video->packet);
    video->draining = 0;
    return 0;
}

/* SSE2 is baseline on Windows x64. Keep alpha itself by giving it a factor of
 * 255. For 0 <= x <= 255*255, ((x+128)*257)>>16 equals (x+127)/255. */
static inline __m128i premultiply_pair(__m128i bgra) {
    __m128i alpha = _mm_shufflelo_epi16(bgra, _MM_SHUFFLE(3, 3, 3, 3));
    alpha = _mm_shufflehi_epi16(alpha, _MM_SHUFFLE(3, 3, 3, 3));
    alpha = _mm_or_si128(alpha, _mm_set_epi16(255, 0, 0, 0, 255, 0, 0, 0));
    __m128i product = _mm_mullo_epi16(bgra, alpha);
    return _mm_mulhi_epu16(_mm_add_epi16(product, _mm_set1_epi16(128)), _mm_set1_epi16(257));
}

static void premultiply_row(uint8_t *pixel, int width) {
    const __m128i zero = _mm_setzero_si128();
    for (; width >= 4; width -= 4, pixel += 16) {
        __m128i bgra = _mm_loadu_si128((const __m128i *)pixel);
        __m128i lo = premultiply_pair(_mm_unpacklo_epi8(bgra, zero));
        __m128i hi = premultiply_pair(_mm_unpackhi_epi8(bgra, zero));
        _mm_storeu_si128((__m128i *)pixel, _mm_packus_epi16(lo, hi));
    }
    for (; width > 0; --width, pixel += 4) {
        unsigned alpha = pixel[3];
        pixel[0] = (uint8_t)((pixel[0] * alpha + 127) / 255);
        pixel[1] = (uint8_t)((pixel[1] * alpha + 127) / 255);
        pixel[2] = (uint8_t)((pixel[2] * alpha + 127) / 255);
    }
}

static int scale_frame(Decoder *video, int canvas, uint8_t *pixels, char *error, size_t capacity) {
    AVFrame *frame = video->frame;
    if (frame->width <= 0 || frame->height <= 0 || frame->width > TBJI_MAX_DECODE_SIDE ||
        frame->height > TBJI_MAX_DECODE_SIDE) {
        snprintf(error, capacity, "frame is %dx%d, outside the %d pixel limit", frame->width,
            frame->height, TBJI_MAX_DECODE_SIDE);
        return -1;
    }
    if ((int64_t)frame->width * frame->height > TBJI_MAX_DECODE_PIXELS) {
        snprintf(error, capacity, "frame is %dx%d, above the %lld pixel decode budget",
            frame->width, frame->height, (long long)TBJI_MAX_DECODE_PIXELS);
        return -1;
    }
    if (video->source_width == 0 && video->source_height == 0) {
        video->source_width = frame->width;
        video->source_height = frame->height;
    }
    if (frame->width != video->source_width || frame->height != video->source_height) {
        snprintf(error, capacity, "frame is %dx%d, manifest declares %dx%d", frame->width,
            frame->height, video->source_width, video->source_height);
        return -1;
    }
    const AVPixFmtDescriptor *format = av_pix_fmt_desc_get(frame->format);
    if (!format || !(format->flags & AV_PIX_FMT_FLAG_ALPHA)) {
        snprintf(error, capacity, "frame has no alpha channel");
        return -1;
    }
    int longest = frame->width > frame->height ? frame->width : frame->height;
    int width = (int)av_rescale(frame->width, canvas, longest);
    int height = (int)av_rescale(frame->height, canvas, longest);
    if (width < 1) width = 1;
    if (height < 1) height = 1;
    if (!video->scale || video->canvas != canvas || video->input_width != frame->width || video->input_height != frame->height ||
        video->pixel_format != frame->format || video->color_space != frame->colorspace ||
        video->color_range != frame->color_range) {
        video->scale = sws_getCachedContext(video->scale, frame->width, frame->height,
            frame->format, width, height, AV_PIX_FMT_BGRA, SWS_BILINEAR, NULL, NULL, NULL);
        if (!video->scale) return fail(error, capacity, "create color converter", AVERROR(EINVAL));
        int matrix = SWS_CS_DEFAULT;
        if (frame->colorspace == AVCOL_SPC_BT709) matrix = SWS_CS_ITU709;
        if (frame->colorspace == AVCOL_SPC_BT2020_NCL) matrix = SWS_CS_BT2020;
        if (frame->colorspace == AVCOL_SPC_FCC) matrix = SWS_CS_FCC;
        if (frame->colorspace == AVCOL_SPC_SMPTE240M) matrix = SWS_CS_SMPTE240M;
        const int *coefficients = sws_getCoefficients(matrix);
        int result = sws_setColorspaceDetails(video->scale, coefficients, frame->color_range == AVCOL_RANGE_JPEG,
            coefficients, 1, 0, 1 << 16, 1 << 16);
        if (result < 0) return fail(error, capacity, "apply video color space", result);
        video->canvas = canvas;
        video->input_width = frame->width;
        video->input_height = frame->height;
        video->pixel_format = frame->format;
        video->color_space = frame->colorspace;
        video->color_range = frame->color_range;
    }

    int stride = canvas * 4;
    if (width != canvas || height != canvas) memset(pixels, 0, (size_t)stride * canvas);
    uint8_t *top = pixels + (canvas - height) * stride + ((canvas - width) / 2) * 4;
    uint8_t *planes[4] = { top };
    int strides[4] = { stride };
    int result = sws_scale(video->scale, (const uint8_t *const *)frame->data, frame->linesize,
        0, frame->height, planes, strides);
    if (result != height) return fail(error, capacity, "convert BGRA frame", result < 0 ? result : AVERROR_INVALIDDATA);
    for (int row = 0; row < height; ++row) {
        premultiply_row(top + row * stride, width);
    }
    return 1;
}

int tbji_video_read(Decoder *video, int canvas, uint8_t *pixels, int64_t *pts, int64_t *duration,
                    char *error, size_t capacity) {
    for (;;) {
        int result = avcodec_receive_frame(video->codec, video->frame);
        if (result == AVERROR_EOF) return 0;
        if (result >= 0) break;
        if (result != AVERROR(EAGAIN) || video->draining) return fail(error, capacity, "decode frame", result);
        do {
            result = av_read_frame(video->format, video->packet);
            if (result < 0 || video->packet->stream_index == video->stream) break;
            av_packet_unref(video->packet);
        } while (1);
        if (result == AVERROR_EOF) {
            video->draining = 1;
            result = avcodec_send_packet(video->codec, NULL);
        } else if (result >= 0) {
            result = avcodec_send_packet(video->codec, video->packet);
            av_packet_unref(video->packet);
        } else {
            return fail(error, capacity, "read media packet", result);
        }
        if (result < 0) return fail(error, capacity, "submit media packet", result);
    }
    int64_t timestamp = video->frame->best_effort_timestamp;
    *pts = timestamp == AV_NOPTS_VALUE ? INT64_MIN : av_rescale_q(timestamp, video->time_base, AV_TIME_BASE_Q);
    *duration = video->still ? 1 : (video->frame->duration > 0
        ? av_rescale_q(video->frame->duration, video->time_base, AV_TIME_BASE_Q)
        : video->fallback_duration);
    if (*duration <= 0) return fail(error, capacity, "read frame duration", AVERROR_INVALIDDATA);
    int result = scale_frame(video, canvas, pixels, error, capacity);
    av_frame_unref(video->frame);
    return result;
}

