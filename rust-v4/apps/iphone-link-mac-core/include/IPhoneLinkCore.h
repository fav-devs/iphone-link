// The C interface of iphone-link-mac-core (src/ffi.rs), for the SwiftUI app.
// Keep in step with ffi.rs and engine.rs.

#ifndef IPHONE_LINK_CORE_H
#define IPHONE_LINK_CORE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/// Where a frame's picture is in its buffer and how to turn it.
typedef struct IplFrameInfo {
    uint32_t crop_x;
    uint32_t crop_y;
    uint32_t crop_w;
    uint32_t crop_h;
    uint32_t buffer_w;
    uint32_t buffer_h;
    /// Show the crop turned this many degrees clockwise (0, 90, 180, 270).
    uint32_t rotation;
} IplFrameInfo;

/// One JSON event (state, settings, status, notice, agent_info,
/// video_error, video_stopped, shortcut_url). The string is only valid during the call.
typedef void (*IplEventCallback)(void *ctx, const char *json);

/// One decoded frame: a +1 retained BGRA, IOSurface-backed CVPixelBufferRef
/// that the callee releases. `info` is only valid during the call.
typedef void (*IplFrameCallback)(void *ctx, void *pixel_buffer, const IplFrameInfo *info);

/// Modifier bits for ipl_key.
enum {
    IPL_MOD_COMMAND = 1,
    IPL_MOD_OPTION = 2,
    IPL_MOD_CONTROL = 4,
    IPL_MOD_SHIFT = 8,
};

/// Starts the engine once; later calls send the settings and state again.
void ipl_start(void *ctx, IplEventCallback on_event, IplFrameCallback on_frame);

/// Runs a JSON command; free the JSON reply with ipl_string_free.
char *ipl_command(const char *json);
void ipl_string_free(char *s);

/// Mouse on the video view: kind 0 down, 1 drag, 2 up. Points, origin top-left.
void ipl_pointer(int32_t kind, float x, float y, float w, float h);

/// Scroll wheel or trackpad on the video view (NSEvent scrollingDeltaX/Y).
void ipl_scroll(float x, float y, float dx, float dy, float w, float h);

/// A key on the video view. Returns 1 used, 0 not used, 2 Quit, 3 Close Window.
int32_t ipl_key(const char *chars, uint32_t mods);

/// Like ipl_pointer, with the point on the picture as shown: 0..1 from its
/// top-left, after the app's own zoom, crop and tilt. A press outside 0..1
/// is ignored; drags are clamped.
void ipl_pointer_norm(int32_t kind, float nx, float ny);

/// Like ipl_scroll, with the point on the picture as shown (0..1) and the
/// picture's size on screen in points.
void ipl_scroll_norm(float nx, float ny, float dx, float dy, float shown_w, float shown_h);

/// The iPhone's latest attitude from the Link Motion app, in radians.
/// Returns false, leaving the outputs alone, with no recent sample.
bool ipl_motion_attitude(float *roll, float *pitch);

/// Text recognition for the agent API's ocr and find_text tools. Gets
/// width * height * 4 RGBA bytes; returns a malloc'ed JSON array of
/// {"text", "x1", "y1", "x2", "y2"} in pixels from the top-left, or NULL.
/// The engine frees it with free(). Called on the engine's threads.
typedef char *(*IplOcrCallback)(const uint8_t *rgba, size_t width, size_t height);
void ipl_set_ocr_provider(IplOcrCallback cb);

#ifdef __cplusplus
}
#endif

#endif
