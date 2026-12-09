/*
 * iphone_link_win_core.dll: the engine of iPhone Link's WinUI 3 app.
 * The C# app declares the same functions in Core/Native.cs.
 *
 * Commands and events are JSON (see src/engine.rs). Events arrive on the
 * engine's threads; the app moves them to its UI thread.
 */
#pragma once
#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef void (*ipl_event_cb)(void *ctx, const char *json);

/* Starts the engine once; a second call sends the settings again. */
void ipl_start(void *ctx, ipl_event_cb cb);

/* Runs {"cmd": ...}; returns {"ok": true, ...} or {"ok": false, "error"}.
 * Free the answer with ipl_string_free. */
char *ipl_command(const char *json);
void ipl_string_free(char *s);

/* The mouse on the shown picture: kind 0 down, 1 drag, 2 up; x, y in 0..1. */
void ipl_pointer(int32_t kind, float nx, float ny);
/* A scroll in wheel units (120 a notch), positive up and right. */
void ipl_wheel(float nx, float ny, int32_t dx, int32_t dy, bool ctrl);
/* A key: kind 0 down, 1 up; vk is the Windows virtual-key code. */
void ipl_key(int32_t kind, uint16_t vk, bool ctrl, bool alt, bool shift, bool repeat);
/* A typed character as a Unicode code point. */
void ipl_char(uint32_t codepoint, bool ctrl, bool alt);

/* For `iPhoneLink.exe --repair-amds-elevated`: 0 when the service restarted. */
int32_t ipl_repair_amds_elevated(void);

#ifdef __cplusplus
}
#endif
